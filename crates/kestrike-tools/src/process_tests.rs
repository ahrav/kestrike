use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use super::{Interrupt, Interrupted, capture};
use crate::process_support::{Pinned, Stat, records};
use crate::restart::{Start, runs_its_own_rows, started_again};

#[test]
fn a_recorded_signal_kills_a_captured_child_and_returns_the_interruption() {
    let interrupt = Interrupt::new();
    let scratch = crate::paths::tests::Scratch::new("capture");
    let marker = scratch.0.join("marker");
    let mut command = Command::new("sh");
    command
        .args([
            "-c",
            "echo $$ > \"$1.tmp\" && mv \"$1.tmp\" \"$1\"; exec sleep 600",
            "sh",
        ])
        .arg(&marker);
    let (stop, elapsed) = std::thread::scope(|scope| {
        let signaled = scope.spawn(|| {
            let start = Instant::now();
            while !marker.exists() && start.elapsed() < Duration::from_secs(30) {
                std::thread::sleep(Duration::from_millis(5));
            }
            interrupt.record(libc::SIGTERM);
            interrupt.record(libc::SIGINT);
            Instant::now()
        });
        let stop =
            capture(&mut command, &interrupt).expect_err("the recorded signal ends the capture");
        let returned = Instant::now();
        let signaled = signaled.join().expect("the signalling thread ends");
        (stop, returned.saturating_duration_since(signaled))
    });
    assert_eq!(
        interrupt.recorded(),
        Some(libc::SIGTERM),
        "a later signal changes nothing"
    );
    assert_eq!(stop, Interrupted(libc::SIGTERM));
    let pid = std::fs::read_to_string(&marker).expect("the child wrote its pid");
    let pid = pid.trim();
    assert!(
        !Path::new(&format!("/proc/{pid}")).exists(),
        "the child {pid} is killed and reaped"
    );
    assert!(
        elapsed < Duration::from_secs(1),
        "the capture returned {elapsed:?} after the signal"
    );
}

#[test]
fn a_capture_waits_for_the_child_and_its_output() {
    let interrupt = Interrupt::new();
    let mut command = Command::new("sh");
    command.args(["-c", "printf out; printf err >&2; exit 3"]);
    let output = capture(&mut command, &interrupt)
        .expect("no signal")
        .expect("the child runs");
    assert_eq!(
        (
            output.status.code(),
            output.stdout.as_slice(),
            output.stderr.as_slice()
        ),
        (Some(3), &b"out"[..], &b"err"[..])
    );
}

pub(crate) const UNSTARTED: &str =
    "the fixture starts no child under the action its runner handed down";

/// `sole_waiter` checks the action of SIGCHLD once. The caller keeps SIGCHLD waitable and stays
/// the only waiter of its child until its last use of the child's id.
///
/// # Panics
///
/// `sole_waiter` panics if this process ignores SIGCHLD or carries `SA_NOCLDWAIT`: the kernel would
/// then reap a fixture's untraced child, and the child's id could name another process.
pub(crate) fn sole_waiter() {
    if let Err(reason) = super::refuse_ignored_sigchld() {
        panic!("{UNSTARTED}: {reason}");
    }
}

/// `group_leader` calls [`sole_waiter`] before spawning so the kernel cannot automatically reap the
/// leader and release its PID for reuse.
fn group_leader(script: &str) -> std::process::Child {
    use std::os::unix::process::CommandExt;
    sole_waiter();
    Command::new("sh")
        .args(["-c", script])
        .process_group(0)
        .spawn()
        .expect("the leader starts")
}

/// # Panics
///
/// `masked` panics if reading `/proc/{pid}/status` fails, the line that opens with `mask` is
/// missing, or its value fails to parse as a hexadecimal `u64`.
fn masked(pid: u32, mask: &str, signal: i32) -> bool {
    let text = std::fs::read_to_string(format!("/proc/{pid}/status")).expect("the status reads");
    let held = text
        .lines()
        .find_map(|line| line.strip_prefix(mask))
        .and_then(|mask| u64::from_str_radix(mask.trim(), 16).ok())
        .unwrap_or_else(|| panic!("a {mask} line"));
    held & (1 << (signal - 1)) != 0
}

/// # Panics
///
/// As [`masked`].
fn ignores_term(pid: u32) -> bool {
    masked(pid, "SigIgn:", libc::SIGTERM)
}

/// `held_ignoring_term` starts, through [`piped`], a group leader that ignores SIGTERM and blocks in
/// `read` on a pipe whose writer the returned `Held` owns, and returns once the leader's status
/// shows SIGTERM ignored. The leader exits when the pipe's last writer closes, as when the test
/// process ends.
fn held_ignoring_term() -> Held {
    let child = piped("trap '' TERM; read line");
    let start = Instant::now();
    while !ignores_term(child.id()) {
        let waited = start.elapsed();
        assert!(waited < WAIT, "the leader ignores SIGTERM within {WAIT:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
    child
}

/// For each `signal_group` call that `stop` asks for, `recorded_stop` samples the leader's state before
/// the call and records a timestamp after the call returns. Entries at the same index describe the
/// same call. The sender is [`group_signal`] on the pin of `held`.
fn recorded_stop(
    held: &mut Held,
    stop: &super::GroupStop<'_>,
) -> (Vec<(i32, super::Leader)>, Vec<Instant>, super::GroupStopped) {
    let (child, pinned) = (&mut held.child, &held.pinned);
    let pid = child.id();
    let mut sent = Vec::new();
    let mut times = Vec::new();
    let mut send = |group: libc::pid_t, signal: i32| {
        sent.push((signal, super::leader(pid).expect("the state reads")));
        let delivered = group_signal(pinned, group, signal);
        times.push(Instant::now());
        delivered
    };
    let stopped = stop_sending(child, stop, &mut send).expect("the stop runs");
    (sent, times, stopped)
}

fn stop_sending(
    child: &mut std::process::Child,
    stop: &super::GroupStop<'_>,
    send: &mut dyn FnMut(libc::pid_t, i32) -> std::io::Result<bool>,
) -> std::io::Result<super::GroupStopped> {
    stop_under(child, stop, Path::new("/proc"), send)
}

/// `identity` opens the stop's identity on the id of `child`, as [`super::stop_group`] does at its
/// entry.
///
/// # Panics
///
/// `identity` panics if opening the child's identity or querying the leader's initial state fails.
fn identity(child: &std::process::Child) -> super::Identity {
    match super::Identity::of(child.id(), &mut super::pidfd) {
        Ok(identity) => identity,
        Err(unheld) => panic!("the identity of the case's leader opens: {unheld:?}"),
    }
}

/// `stop_under` runs [`super::stop_with`] on the procfs `root` with `send` as the group's sender.
/// The identity that [`identity`] opens on `child` answers leader-state queries and sends the
/// leader's own SIGKILL.
fn stop_under(
    child: &mut std::process::Child,
    stop: &super::GroupStop<'_>,
    root: &Path,
    send: &mut dyn FnMut(libc::pid_t, i32) -> std::io::Result<bool>,
) -> std::io::Result<super::GroupStopped> {
    let leader = identity(child);
    super::stop_with(
        child,
        stop,
        root,
        send,
        &mut |asked| leader.state(asked),
        &mut || leader.kill(),
    )
}

/// `waits_of` runs `stop` on the calling thread and returns `(result, (tries, waits))`. `tries`
/// counts that thread's calls to `try_waited` during `stop`; `waits` counts its calls to
/// `awaited`. The source test checks that the stop routes every child-handle wait through one of
/// these functions.
fn waits_of<T>(stop: impl FnOnce() -> T) -> (T, (usize, usize)) {
    let before = super::WAITS.get();
    let stopped = stop();
    let after = super::WAITS.get();
    (stopped, (after.0 - before.0, after.1 - before.1))
}

/// The stop's functions stand between `stop_group` and `drain` in the module's source. Among the
/// code lines there, one calls `try_wait` and one calls `wait`: the bodies of `try_waited` and
/// `awaited`, which count their calls for [`waits_of`].
#[test]
fn the_stop_waits_through_a_handle_in_its_two_counted_functions_alone() {
    let source = include_str!("process.rs");
    let from = source.find("pub(crate) fn stop_group(");
    let to = source.find("pub(crate) fn drain(");
    let (from, to) = (
        from.expect("the stop"),
        to.expect("the item behind the stop"),
    );
    let waits: Vec<&str> = source[from..to]
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("//"))
        .filter(|line| line.contains(".try_wait(") || line.contains(".wait("))
        .collect();
    assert_eq!(waits, ["child.try_wait()", "child.wait()"]);
}

/// `readable` polls `descriptor` for input, returns `false` on timeout or any error other than
/// `EINTR`, and returns `true` when `poll` returns 1. After `EINTR`, `readable` retries with the
/// time left of `limit` since the call.
fn readable(descriptor: std::os::fd::BorrowedFd<'_>, limit: Duration) -> bool {
    use std::os::fd::AsRawFd;
    let start = Instant::now();
    loop {
        let left = limit.saturating_sub(start.elapsed()).as_millis();
        let mut polled = libc::pollfd {
            fd: descriptor.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let left = libc::c_int::try_from(left).unwrap_or(libc::c_int::MAX);
        // SAFETY: `polled` is one initialized `pollfd` that outlives the call, and the count is 1.
        let ready = unsafe { libc::poll(&mut polled, 1, left) };
        let interrupted = std::io::ErrorKind::Interrupted;
        if ready >= 0 || std::io::Error::last_os_error().kind() != interrupted {
            return ready == 1;
        }
    }
}

/// `reap_outside` takes the status of the leader `pinned` holds with `waitpid` on its id, outside
/// the leader's handle. The caller holds the leader unreaped at the call, so the id names it.
///
/// # Panics
///
/// The leader's pidfd shows no exit within [`WAIT`], or `waitpid` returns another id.
fn reap_outside(pinned: &Pinned) {
    use std::os::fd::AsFd;
    assert!(
        readable(pinned.as_fd(), WAIT),
        "the leader {} ends within {WAIT:?}",
        pinned.pid
    );
    let mut status = 0;
    // SAFETY: `waitpid` writes the status into `status`, a local that outlives the call.
    let reaped = unsafe { libc::waitpid(pinned.pid, &mut status, 0) };
    assert_eq!(reaped, pinned.pid, "the leader is reaped outside the stop");
}

/// `reaped_where_taken` asks `send` for `signal` to `group` and passes its answer on. Where the
/// answer is `Ok(true)` it first calls [`reap_outside`] on the leader `pinned` holds. After a
/// refused signal or an empty group the leader can still run, and [`reap_outside`] would wait
/// for an end the case did not cause.
fn reaped_where_taken(
    pinned: &Pinned,
    group: libc::pid_t,
    signal: i32,
    send: &mut dyn FnMut(libc::pid_t, i32) -> std::io::Result<bool>,
) -> std::io::Result<bool> {
    let delivered = send(group, signal);
    if matches!(delivered, Ok(true)) {
        reap_outside(pinned);
    }
    delivered
}

/// `forwarded` passes `signal` for `group` to `forward` while `group` is the id of the leader that
/// `pinned` holds and the pin reads that leader as unreaped, and returns `EPERM` otherwise. An
/// unreaped leader reserves its id, so `group` then names that leader's own group. The pin names the
/// leader the case started, whatever process holds its id later. The case must be its leader's only
/// waiter from the spawn to each call, so the leader stays unreaped between the pin's read and the
/// send.
///
/// # Errors
///
/// `EPERM` for another group and for a reaped leader, the error of a probe of the pin that fails,
/// and the error of `forward`.
fn forwarded(
    pinned: &Pinned,
    group: libc::pid_t,
    signal: i32,
    forward: &mut dyn FnMut(libc::pid_t, i32) -> std::io::Result<bool>,
) -> std::io::Result<bool> {
    if group != pinned.pid || !pinned.signal(0)? {
        return Err(refusal(libc::EPERM));
    }
    forward(group, signal)
}

/// `group_signal` sends `signal` to the process group `group` with `killpg` where [`forwarded`]
/// admits it: `group` is the id of the leader `pinned` holds and the pin reads that leader as
/// unreaped. Every other call returns `EPERM` and sends nothing.
fn group_signal(pinned: &Pinned, group: libc::pid_t, signal: i32) -> std::io::Result<bool> {
    forwarded(pinned, group, signal, &mut super::signal_group)
}

/// The second child that [`beside`] starts in the case leader's process group, `group`. While the
/// kernel holds the second child, running or ended, the group's id stays in use: after the
/// leader's reap the kernel gives the id to no other process, a signal for the id's group reaches
/// the members that group still has, the second child among them, and a wait for the id finds no
/// child.
struct Second {
    child: Held,
    group: libc::pid_t,
}

/// `beside` starts a shell in the process group that `leader` leads, with SIGTERM unblocked and at
/// its default action, and returns the child after the shell echoes the probe line `x`.
///
/// # Panics
///
/// The leader's pin reads it as reaped before the spawn or behind it, the spawn fails, the shell
/// gives no answer, or the shell that answered ignores, blocks or catches SIGTERM.
fn beside(leader: &Held) -> Second {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;
    sole_waiter();
    let group = leader.pinned.pid;
    assert!(!leader.pinned.reaped(), "the leader is unreaped");
    let shell = Command::new("/usr/bin/env")
        .args(["--default-signal=TERM", "sh", "-c"])
        .arg("while read -r line; do echo \"$line\"; done")
        .env_remove("TMOUT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .process_group(group)
        .spawn();
    let child = Held::new(shell.expect("the second child joins the leader's group"));
    let mut second = Second { child, group };
    assert!(
        !leader.pinned.reaped(),
        "the leader is unreaped behind the second child's start"
    );
    assert!(answers(&mut second), "the second child runs its loop");
    assert!(
        !ignores_term(second.child.id()),
        "the second child takes SIGTERM at its default action"
    );
    assert!(
        !masked(second.child.id(), "SigBlk:", libc::SIGTERM),
        "the second child has SIGTERM unblocked"
    );
    assert!(
        !masked(second.child.id(), "SigCgt:", libc::SIGTERM),
        "the second child has no handler of SIGTERM"
    );
    second
}

/// `answers` writes the line `x` to the standard input of `second` and returns `true` if the write
/// succeeds and the reads of its standard output, each behind a [`readable`] that returns `true`
/// with [`WAIT`] as the poll budget, give that line.
fn answers(second: &mut Second) -> bool {
    use std::io::{Read, Write};
    use std::os::fd::AsFd;
    let child: &mut std::process::Child = &mut second.child;
    let (Some(input), Some(output)) = (child.stdin.as_mut(), child.stdout.as_mut()) else {
        return false;
    };
    if input.write_all(b"x\n").is_err() {
        return false;
    }
    let (mut line, mut bytes) = (Vec::new(), [0; 2]);
    while line.len() < 2 && readable(output.as_fd(), WAIT) {
        match output.read(&mut bytes) {
            Ok(count) if count > 0 => line.extend_from_slice(&bytes[..count]),
            _ => break,
        }
    }
    line == b"x\n"
}

/// `spared` returns `false` where `second` gives no answer. Where it answers, `spared` runs the
/// control and returns `true`: it sends SIGKILL to the group of `second` and takes the status of
/// `second` through its handle once its pidfd shows an exit, with [`WAIT`] as the poll budget.
///
/// # Panics
///
/// Ahead of the control's signal, the pin of `second` reads it as reaped or `getpgid` names
/// another group than the one it joined. Behind it, the group took no signal or the status of
/// `second` is not SIGKILL's.
fn spared(second: Second) -> bool {
    spared_with(second, &mut super::signal_group)
}

/// `spared_with` is [`spared`] with `send` sending the control's SIGKILL to the group.
fn spared_with(
    mut second: Second,
    send: &mut dyn FnMut(libc::pid_t, i32) -> std::io::Result<bool>,
) -> bool {
    use std::os::fd::AsFd;
    if !answers(&mut second) {
        return false;
    }
    let (group, pid) = (second.group, second.child.pinned.pid);
    // SAFETY: `getpgid` takes one integer and touches no memory of the caller.
    let joined = !second.child.pinned.reaped() && unsafe { libc::getpgid(pid) } == group;
    assert!(joined, "the case holds {pid} unreaped in the group {group}");
    let sent = send(group, libc::SIGKILL);
    let ended = readable(second.child.pinned.as_fd(), WAIT);
    let status = ended.then(|| second.child.wait().ok()).flatten();
    assert!(
        matches!(sent, Ok(true))
            && status.and_then(|status| status.signal()) == Some(libc::SIGKILL),
        "a signal to the group {group} ends its second child: {sent:?}, {status:?}"
    );
    true
}

/// `unreaped` asserts that `pinned` reads the leader as unreaped. A case calls it ahead of a kill
/// or a wait through the leader's handle, which go by the leader's id: the id names the leader
/// while it is unreaped, the case is its only waiter, and SIGCHLD is neither ignored nor set with
/// `SA_NOCLDWAIT`, from this read through that kill or wait.
///
/// # Panics
///
/// The pin reads the leader as reaped: the kernel may then give the id to another process.
fn unreaped(pinned: &Pinned, name: &str) {
    assert!(
        !pinned.reaped(),
        "{name}: the leader the case started is reaped"
    );
}

/// `forwarded` calls its sender once for the group of a leader held unreaped, an ended one included.
/// It returns `EPERM` with zero calls for another group and for the leader's id once the case has
/// reaped the leader. [`group_signal`] returns `EPERM` for the reaped leader's id while a second
/// child of the case holds that id's group: that child would receive a signal sent to the group.
/// [`reaped_where_taken`] propagates `EPERM` and `Ok(false)` for an exited leader and leaves it
/// unreaped.
#[test]
fn a_case_s_sender_forwards_only_to_the_group_of_its_unreaped_leader() {
    let mut child = Held::new(group_leader("exec sleep 120"));
    let pid = pid_of(&child);
    let second = beside(&child);
    let mut calls = Vec::new();
    let mut record = |group: libc::pid_t, signal: i32| {
        calls.push((group, signal));
        Ok(true)
    };
    let running = forwarded(&child.pinned, pid, libc::SIGTERM, &mut record);
    let other = forwarded(&child.pinned, pid + 1, libc::SIGTERM, &mut record);
    child.kill().expect("the case kills its child");
    assert_eq!(held_ended(child.id()), super::Held::Ended(-libc::SIGKILL));
    let ended = forwarded(&child.pinned, pid, libc::SIGKILL, &mut record);
    let (mut denied, mut vacant) = (
        |_: libc::pid_t, _: i32| Err(refusal(libc::EPERM)),
        |_: libc::pid_t, _: i32| Ok(false),
    );
    let refused = reaped_where_taken(&child.pinned, pid, libc::SIGKILL, &mut denied);
    let empty = reaped_where_taken(&child.pinned, pid, libc::SIGKILL, &mut vacant);
    unreaped(&child.pinned, "behind a refused and an empty answer");
    child.wait().expect("the case reaps its child");
    let reaped = forwarded(&child.pinned, pid, libc::SIGKILL, &mut record);
    let real = group_signal(&child.pinned, pid, libc::SIGKILL);
    let spared = spared(second);
    let code = |sent: std::io::Result<bool>| sent.map_err(|error| error.raw_os_error());
    assert_eq!(code(refused), Err(Some(libc::EPERM)), "a refused answer");
    assert_eq!(code(empty), Ok(false), "an empty group's answer");
    assert_eq!(code(running), Ok(true), "a running leader");
    assert_eq!(code(other), Err(Some(libc::EPERM)), "another group");
    assert_eq!(code(ended), Ok(true), "an ended leader held unreaped");
    assert_eq!(code(reaped), Err(Some(libc::EPERM)), "a reaped leader");
    assert_eq!(calls, [(pid, libc::SIGTERM), (pid, libc::SIGKILL)]);
    assert_eq!(code(real), Err(Some(libc::EPERM)), "the real group");
    assert!(spared, "the second child of the reaped leader's group");
}

/// The other leader is live, so trusting `Second::group` would target that leader's group with
/// SIGKILL.
#[test]
fn a_second_child_named_with_another_group_is_refused_ahead_of_the_control_s_signal() {
    let (leader, other) = (piped("read line"), piped("read line"));
    let second = beside(&leader);
    let (pid, group) = (second.child.pinned.pid, other.pinned.pid);
    let misnamed = Second {
        child: second.child,
        group,
    };
    let mut requests = Vec::new();
    let mut record = |group: libc::pid_t, signal: i32| {
        requests.push((group, signal));
        Ok(true)
    };
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        spared_with(misnamed, &mut record)
    }));
    let text = refused
        .err()
        .and_then(|panic| panic.downcast::<String>().ok());
    let words = format!("the case holds {pid} unreaped in the group {group}");
    assert_eq!(text.as_deref(), Some(&words));
    assert_eq!(requests, [], "the control's signal");
    assert!(!other.pinned.ended(), "the other leader runs on");
}

pub(crate) fn pid_of(child: &std::process::Child) -> libc::pid_t {
    libc::pid_t::try_from(child.id()).expect("a process id fits pid_t")
}

/// [`Held::new`] pins the case's child with a pidfd. `Held::drop` checks what the pin reads. While
/// the pin reads the child as unreaped, the child's id names it alone. A child that still runs
/// triggers two SIGKILL attempts: `Held::drop` first targets the process group named by the
/// child's id, the one it leads where the case started it as a leader, and then targets the child
/// through the pin. If the pinned send returns `Ok(true)`, `Held::drop` waits for the child's
/// status through the pin. For an ended, unreaped child, `Held::drop` goes directly to the same
/// wait and leaves the remaining group members untouched. Once the pin reads the child as reaped,
/// whether a wait through the handle or a wait outside it took the status, `Held::drop` returns
/// immediately. A probe error leads directly to the nonblocking reap. A pinned SIGKILL error leads
/// to the same reap after `Held::drop` has attempted the group SIGKILL by PID. For that reap,
/// `reap_through` calls `waitid` on the pidfd with `WNOHANG` and retries on `EINTR`.
///
/// The pidfd names the child for the signals and the wait that go through it; the child's id
/// stays its own only while the child is unreaped. `Held::drop` sends the group's SIGKILL by the
/// id behind the pin's read, and `kill`, `wait` and `try_wait` of the `Child` reached through
/// `Deref` use the `Child` handle's PID directly. The id names the child for those acts only
/// while the case is the child's only waiter and SIGCHLD is neither ignored nor set with
/// `SA_NOCLDWAIT`, from [`Held::new`] through the act; a handle that has itself reaped the child
/// answers from its stored status. A caller must leave the `Child` behind `DerefMut` in place:
/// the pin stays with the child that `new` took.
pub(crate) struct Held {
    child: std::process::Child,
    pinned: Pinned,
}

/// The panic message of [`Held::new`] in a process whose SIGCHLD action makes the kernel reap its
/// children.
const UNWAITED: &str = "a guard pins no child of a process whose children the kernel reaps";

impl Held {
    /// The caller must pass an unreaped child so its PID still identifies it when `new` opens the
    /// pidfd. `new` checks through [`waitable`] that the id names an unreaped child of this
    /// process; that check cannot tell `child` from another child of this process that took the
    /// id behind a reap.
    ///
    /// # Panics
    ///
    /// This process ignores SIGCHLD or carries `SA_NOCLDWAIT`, under which the kernel reaps a
    /// child as it ends and can give its id to another process; [`waitable`] finds no child at
    /// the id; or the pidfd cannot be opened. On the first two, `new` drops the `Child` handle.
    /// If opening the pidfd panics, [`pin_of`] attempts SIGKILL first on the group named by the
    /// child's PID and then on the child. It calls `wait` if `child.kill()` succeeds and resumes
    /// the panic. The SIGCHLD check panics with [`UNWAITED`]. The starter test treats
    /// [`super::SIGCHLD_IGNORED`] as a refusal before spawn.
    pub(crate) fn new(mut child: std::process::Child) -> Self {
        assert!(super::refuse_ignored_sigchld().is_ok(), "{UNWAITED}");
        let pid = pid_of(&child);
        assert!(
            waitable(pid, false).is_some(),
            "a guard pins a child that no wait has reaped: {pid}"
        );
        let pinned = pin_of(&mut child);
        Self { child, pinned }
    }
}

/// `pin_of` opens the pidfd pin of `child`, an unreaped child of this process that the caller alone
/// waits for while SIGCHLD is neither ignored nor set with `SA_NOCLDWAIT`. Where the open panics,
/// `pin_of` sends SIGKILL to the group the child's id names and to the child through its handle,
/// waits through the handle if either send succeeded, and resumes the panic.
pub(crate) fn pin_of(child: &mut std::process::Child) -> Pinned {
    let opened = std::panic::AssertUnwindSafe(|| Pinned::child(child));
    match std::panic::catch_unwind(opened) {
        Ok(pinned) => pinned,
        Err(panic) => {
            // SAFETY: `killpg` takes two integers and touches no memory of the caller. The child
            // is unreaped and the caller is its only waiter, so the id names the group the child
            // leads or no group.
            let grouped = unsafe { libc::killpg(pid_of(child), libc::SIGKILL) } == 0;
            if child.kill().is_ok() || grouped {
                let _ = child.wait();
            }
            std::panic::resume_unwind(panic)
        }
    }
}

impl std::ops::Deref for Held {
    type Target = std::process::Child;

    fn deref(&self) -> &Self::Target {
        &self.child
    }
}

impl std::ops::DerefMut for Held {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.child
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let wait = match self.pinned.signal(0) {
            Ok(false) => return,
            Ok(true) if self.pinned.ended() => 0,
            Ok(true) => {
                // SAFETY: `killpg` takes two integers and touches no memory of the caller. The
                // pin has just read the child as unreaped, so the id names the group the child
                // leads or no group while the case is the child's only waiter and SIGCHLD is
                // neither ignored nor set with `SA_NOCLDWAIT`.
                unsafe { libc::killpg(self.pinned.pid, libc::SIGKILL) };
                match self.pinned.signal(libc::SIGKILL) {
                    Ok(true) => 0,
                    _ => libc::WNOHANG,
                }
            }
            Err(_) => libc::WNOHANG,
        };
        reap_through(&self.pinned, wait);
    }
}

/// `reap_through` takes the status of the process `pinned` holds by `waitid` on the pidfd with the
/// option `wait`: 0 for a child that has ended or that took SIGKILL, whose end the call waits
/// for, and `WNOHANG` for a call that returns at once. It calls `waitid` again where a signal
/// interrupts it, returns at `ECHILD`, and prints every other error to the standard error stream.
fn reap_through(pinned: &Pinned, wait: libc::c_int) {
    use std::os::fd::{AsFd, AsRawFd};
    let Ok(held) = libc::id_t::try_from(pinned.as_fd().as_raw_fd()) else {
        return;
    };
    loop {
        // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` fills through a pointer to a
        // local that outlives the call.
        let found = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            libc::waitid(libc::P_PIDFD, held, &mut info, libc::WEXITED | wait)
        };
        if found == 0 {
            return;
        }
        let error = std::io::Error::last_os_error();
        match error.raw_os_error() {
            Some(libc::EINTR) => {}
            Some(libc::ECHILD) => return,
            _ => {
                use std::io::Write;
                let pid = pinned.pid;
                let _ = writeln!(
                    std::io::stderr(),
                    "the wait for the child {pid} failed: {error}"
                );
                return;
            }
        }
    }
}

/// `waitable` asks for the child `pid` of this process with a `waitid` that leaves the child's status
/// in place for its reaper: `Some(true)` for a child that has ended and is held unreaped,
/// `Some(false)` for one that runs, and `None` where this process has no such child, as after its
/// reap. With `ended` the call waits for a running child's end.
///
/// # Panics
///
/// `waitid` fails with an error other than `ECHILD`.
pub(crate) fn waitable(pid: libc::pid_t, ended: bool) -> Option<bool> {
    let id = libc::id_t::try_from(pid).expect("a process id is positive");
    let wait = if ended { 0 } else { libc::WNOHANG };
    // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` fills through a pointer to a local
    // that outlives the call; `si_pid` reads the field `waitid` set, or the zero it left.
    let (found, child) = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let options = libc::WEXITED | libc::WNOWAIT | wait;
        let found = libc::waitid(libc::P_PID, id, &mut info, options);
        (found, info.si_pid())
    };
    if found == 0 {
        return Some(child == pid);
    }
    let error = std::io::Error::last_os_error();
    assert_eq!(error.raw_os_error(), Some(libc::ECHILD), "waitid: {error}");
    None
}

/// `open_record` opens the `/proc/<pid>/stat` record of this process's child `pid`, which is held unreaped.
/// The open record names that one process, whatever process holds its id later.
pub(crate) fn open_record(pid: libc::pid_t) -> std::fs::File {
    let path = format!("/proc/{pid}/stat");
    std::fs::File::open(&path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

/// `released` holds where the process of the open `record` has been reaped, so that a read of the
/// record fails with `ESRCH`. A process that has ended and is held unreaped still reads.
///
/// # Panics
///
/// The read fails with another error.
pub(crate) fn released(record: &std::fs::File) -> bool {
    use std::os::unix::fs::FileExt;
    match record.read_at(&mut [0], 0) {
        Ok(_) => false,
        Err(error) if error.raw_os_error() == Some(libc::ESRCH) => true,
        Err(error) => panic!("the record of a child: {error}"),
    }
}

/// A child a case drops while it runs is killed and reaped by its guard, and so is the group it leads:
/// the dropped leader's record reads as released, and its worker, which ignores SIGTERM and runs while
/// the case's scratch directory stands, is gone. In the control a child killed with no wait behind it
/// has ended and is held unreaped, by a wait that leaves its status in place and by its record, and
/// its record reads as released once it is waited for.
///
/// When `reap_outside` reaps the leader, the guard leaves the surviving group member running:
/// `second` still responds after `drop(leader)`. A leader that has ended and is unreaped at the
/// drop leaves a released record, and `second` still responds. A guard built from a pin that reads
/// reaped and the handle of another running child leaves that child running: [`waitable`] returns
/// `Some(false)` for that child after the guard drops.
#[test]
fn a_child_dropped_before_its_stop_is_killed_and_reaped() {
    use std::os::unix::process::CommandExt;
    let spawn = || {
        sole_waiter();
        let child = Command::new("sleep").arg("120").process_group(0).spawn();
        Held::new(child.expect("the child starts"))
    };
    let mut control = spawn();
    let pid = pid_of(&control);
    let kept = open_record(pid);
    assert_eq!(waitable(pid, false), Some(false), "the child {pid} runs");
    control.kill().expect("killed");
    assert_eq!(
        waitable(pid, true),
        Some(true),
        "the child {pid} is unreaped"
    );
    assert!(!released(&kept), "the child {pid} is unreaped");
    control.wait().expect("reaped");
    assert!(released(&kept), "the child {pid} is reaped");
    let held = spawn();
    let (pid, kept) = (pid_of(&held), open_record(pid_of(&held)));
    let failed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let _held = held;
        std::panic::resume_unwind(Box::new("a case that fails behind its spawn"));
    }));
    assert!(failed.is_err(), "the case failed");
    assert!(released(&kept), "the guard reaped the child {pid}");
    let scratch = crate::paths::tests::Scratch::new("held-group");
    let (leader, worker) = worker_group(&scratch.0, true);
    let kept = open_record(pid_of(&leader));
    drop(leader);
    assert!(released(&kept), "the guard reaped the leader");
    worker.assert_gone("the worker of a dropped leader, which ignores SIGTERM,");
    assert!(scratch.0.is_dir(), "the worker's directory stands");
    let mut leader = Held::new(group_leader("exec sleep 120"));
    let second = beside(&leader);
    leader.kill().expect("the case kills its leader");
    reap_outside(&leader.pinned);
    drop(leader);
    assert!(
        spared(second),
        "the second child of the group that the reaped leader's id names"
    );
    let mut leader = Held::new(group_leader("exec sleep 120"));
    let (pid, second) = (pid_of(&leader), beside(&leader));
    let kept = open_record(pid);
    leader.kill().expect("the case kills its leader");
    assert_eq!(waitable(pid, true), Some(true), "the leader is unreaped");
    drop(leader);
    assert!(released(&kept), "the guard reaped the ended leader");
    assert!(
        spared(second),
        "the second child of an ended leader's group"
    );
    let mut gone = Held::new(group_leader("exec sleep 120"));
    let stale = Pinned::child(&gone);
    gone.kill().expect("the case kills its child");
    gone.wait().expect("the case reaps its child");
    let mut other = group_leader("exec sleep 120");
    let (pid, pinned) = (pid_of(&other), pin_of(&mut other));
    drop(Held {
        child: other,
        pinned: stale,
    });
    let runs = waitable(pid, false);
    let _ = pinned.signal(libc::SIGKILL);
    reap_through(&pinned, 0);
    assert_eq!(runs, Some(false), "the child at the handle's id runs on");
}

const WAIT: Duration = Duration::from_secs(30);
const PAUSE: Duration = Duration::from_millis(20);

/// `stat_fields` is the fields after the command name of a `/proc/<pid>/stat` line whose parent is
/// `parent`, whose process group is `group` and whose thread count is `threads`.
fn stat_fields(state: &str, parent: u32, group: u32, threads: u32) -> Vec<String> {
    let mut fields = vec![state.to_owned(), parent.to_string(), group.to_string()];
    fields.extend((3..17).map(|_| "0".to_owned()));
    fields.push(threads.to_string());
    fields.push("0\n".to_owned());
    fields
}

/// `stat_line` is the `/proc/12/stat` line of the command `name` holding `fields`.
fn stat_line(name: &str, fields: &[String]) -> Vec<u8> {
    format!("12 ({name}) {}", fields.join(" ")).into_bytes()
}

/// The fields are read after the last `)`, so a command name that holds `) Z (` reads as the state that
/// follows it; `Z` is an exited leader only with one thread left, and a stat line of a process that leads
/// no group of its own is refused.
///
/// `spawn` can return before `/proc/<pid>/comm` shows the script's name `NAME`, whose `) Z ` resembles
/// the command-name terminator followed by the zombie state in `/proc/<pid>/stat`. The test waits for
/// `comm` to show `NAME` so the `Leader::Running` assertion exercises the embedded `Z`.
#[test]
fn a_command_name_with_a_parenthesis_and_a_space_is_read() {
    use super::{Leader, parsed};
    const NAME: &str = "x) Z (y";
    let own = std::process::id();
    let line = |name: &str, state: &str, group: u32, threads: u32| {
        stat_line(name, &stat_fields(state, own, group, threads))
    };
    assert_eq!(
        parsed(&line("a) Z (b", "S", 12, 1), 12, own),
        Ok(Leader::Running)
    );
    assert_eq!(
        parsed(&line("a) Z (b", "Z", 12, 1), 12, own),
        Ok(Leader::Exited),
        "the state after the name decides, whatever the name holds"
    );
    assert_eq!(parsed(&line("sh", "Z", 12, 1), 12, own), Ok(Leader::Exited));
    assert_eq!(
        parsed(&line("sh", "Z", 12, 2), 12, own),
        Ok(Leader::Running),
        "a leader whose main thread ended while another runs"
    );
    assert_eq!(
        parsed(&line("sh", "S", 7, 1), 12, own),
        Err("names the process group 7, so the child leads no group of its own".to_owned()),
        "a member of another group"
    );
    assert_eq!(
        parsed(&line("sh", "S", 12, 1), 12, own + 1),
        Ok(Leader::Reaped),
        "a process with another parent holds an id taken again after a reap elsewhere"
    );
    let cut = |count: usize| {
        let mut fields = stat_fields("S", own, 12, 1);
        fields.truncate(count);
        stat_line("sh", &fields)
    };
    for (stat, refusal) in [
        (b"12 (sh)".to_vec(), "holds no state field"),
        (b"12 sh S".to_vec(), "holds no command name"),
        (
            stat_line("sh", &stat_fields("SS", own, 12, 1)),
            "holds no state field",
        ),
        (cut(1), "holds no parent"),
        (cut(2), "holds no process group"),
        (cut(17), "holds no thread count"),
    ] {
        assert_eq!(
            parsed(&stat, 12, own),
            Err(refusal.to_owned()),
            "{}",
            String::from_utf8_lossy(&stat)
        );
    }
    let scratch = crate::paths::tests::Scratch::new("probe-name");
    let program = scratch.0.join(NAME);
    crate::fixtures::tests::script(&program, "#!/bin/sh\nread line\n");
    let mut child = {
        use std::os::unix::process::CommandExt;
        Command::new(&program)
            .stdin(std::process::Stdio::piped())
            .process_group(0)
            .spawn()
            .expect("the script runs")
    };
    let comm = format!("/proc/{}/comm", child.id());
    let mut last = String::new();
    let state = super::polled(WAIT, PAUSE, &|| false, || {
        last = std::fs::read_to_string(&comm)?;
        if last.strip_suffix('\n') != Some(NAME) {
            return Ok(None);
        }
        super::leader(child.id()).map(Some)
    });
    child.kill().expect("the child is killed");
    child.wait().expect("the child is reaped");
    let state = state
        .expect("the name and the state read")
        .unwrap_or_else(|| {
            panic!("the name is {last:?} {WAIT:?} after the start, where {NAME:?} is expected")
        });
    assert_eq!(state, Leader::Running);
}

/// The probe reads a procfs whose `self/status` holds an `NStgid` line of this process's id alone, before
/// it reads the leader's record: a view that names another id, more than one id or none ends each read
/// with an error that names `self/status`, whether the leader's record is present or gone; in the
/// process's own view a gone record of an id that names no child of this process is a reaped leader,
/// and a failed read of either file keeps its kind and names its own path.
#[test]
fn a_procfs_of_another_pid_namespace_is_refused_and_each_error_names_its_path() {
    use super::{Leader, leader_under};
    use std::io::ErrorKind;
    let scratch = crate::paths::tests::Scratch::new("procfs");
    let root = &scratch.0;
    let own = 40;
    std::fs::create_dir(root.join("self")).expect("made");
    std::fs::create_dir(root.join("12")).expect("made");
    std::fs::write(
        root.join("12/stat"),
        stat_line("sh", &stat_fields("S", own, 12, 1)),
    )
    .expect("written");
    let status = root.join("self/status");
    let view = |text: &str| std::fs::write(&status, text).expect("written");
    view("Name:\tsh\nNStgid:\t40\nNSpid:\t40\n");
    assert_eq!(leader_under(root, 12, own).expect("read"), Leader::Running);
    assert_eq!(
        leader_under(root, 1, own).expect("read"),
        Leader::Reaped,
        "the id 1 names no child of this process, so the kernel's answer is ECHILD"
    );
    std::fs::create_dir(root.join("15")).expect("made");
    std::fs::write(
        root.join("15/stat"),
        stat_line("sh", &stat_fields("S", own + 1, 15, 1)),
    )
    .expect("written");
    assert_eq!(
        leader_under(root, 15, own).expect("read"),
        Leader::Reaped,
        "a present record that names another parent reads as a reap elsewhere"
    );
    for text in [
        "NStgid:\t41\n",
        "NStgid:\t7\t40\n",
        "NStgid:\t40\t7\n",
        "NStgid:\n",
        "Name:\tsh\n",
    ] {
        view(text);
        for pid in [12, 13] {
            let error = leader_under(root, pid, own).expect_err(text);
            assert_eq!(error.kind(), ErrorKind::InvalidData, "{text}");
            assert!(error.to_string().contains("self/status"), "{error}");
        }
    }
    std::fs::remove_file(&status).expect("removed");
    let error = leader_under(root, 13, own).expect_err("no view");
    assert_eq!(error.kind(), ErrorKind::NotFound);
    assert!(error.to_string().contains("self/status"), "{error}");
    view("NStgid:\t40\n");
    std::fs::create_dir_all(root.join("14/stat")).expect("made");
    let error = leader_under(root, 14, own).expect_err("a directory reads as no record");
    assert_eq!(error.kind(), ErrorKind::IsADirectory);
    let text = error.to_string();
    assert!(
        text.contains("14/stat") && !text.contains("self/status"),
        "{text}"
    );
}

/// A leader that exits reads as exited and stays unreaped: each signal of the stop is sent while the
/// process table shows it as a zombie, and the reap after the last one gives its exit code.
#[test]
fn an_exited_leader_stays_a_zombie_through_each_signal_and_the_reap_gives_its_code() {
    let mut child = Held::new(group_leader("exit 7"));
    let state = super::leader_left_within(child.id(), WAIT, PAUSE, &|| false);
    assert_eq!(state.expect("the state reads"), super::Leader::Exited);
    let stop = super::GroupStop::new(WAIT, None, Some(WAIT), PAUSE).with_second_grace();
    let (sent, _, stopped) = recorded_stop(&mut child, &stop);
    assert_eq!(
        sent,
        [
            (libc::SIGTERM, super::Leader::Exited),
            (libc::SIGKILL, super::Leader::Exited)
        ]
    );
    let super::GroupStopped::Reaped(status) = stopped else {
        panic!("the leader is reaped: {stopped:?}");
    };
    assert_eq!(status.code(), Some(7));
    assert!(child.pinned.reaped(), "the stop reaped the leader");
}

/// A leader that outlives SIGTERM gets SIGKILL and, with a second grace, the closing SIGKILL once it
/// has exited; without one, the closing SIGKILL alone. A check that holds ends a grace at once.
#[test]
fn a_leader_that_outlives_sigterm_is_killed_as_the_stop_s_values_say() {
    let long = Duration::from_secs(2);
    let mut child = held_ignoring_term();
    let (sent, times, stopped) = recorded_stop(
        &mut child,
        &super::GroupStop::new(long, None, Some(WAIT), PAUSE).with_second_grace(),
    );
    let grace = times[1].saturating_duration_since(times[0]);
    assert!(grace >= long, "SIGKILL followed SIGTERM after {grace:?}");
    assert_eq!(
        sent,
        [
            (libc::SIGTERM, super::Leader::Running),
            (libc::SIGKILL, super::Leader::Running),
            (libc::SIGKILL, super::Leader::Exited)
        ]
    );
    assert!(
        matches!(stopped, super::GroupStopped::Reaped(status) if status.signal() == Some(libc::SIGKILL))
    );
    assert!(child.pinned.reaped(), "the stop reaped the leader");
    let mut child = held_ignoring_term();
    let ends = || true;
    let stop = super::GroupStop::new(WAIT, Some(&ends), None, PAUSE);
    let start = Instant::now();
    let (sent, _, stopped) = recorded_stop(&mut child, &stop);
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "the check ended the grace"
    );
    assert_eq!(
        sent,
        [
            (libc::SIGTERM, super::Leader::Running),
            (libc::SIGKILL, super::Leader::Running)
        ]
    );
    assert!(matches!(stopped, super::GroupStopped::Reaped(_)));
    assert!(child.pinned.reaped(), "the stop reaped the leader");
}

/// A second child of the case holds the group of the leader's id from before the leader's reap, so
/// the id stays in use while the stop runs on it, and that child responds after the stop.
#[test]
fn a_leader_reaped_elsewhere_ends_the_stop_with_no_signal() {
    let mut child = Held::new(group_leader("exit 0"));
    let second = beside(&child);
    reap_outside(&child.pinned);
    let (sent, _, stopped) = recorded_stop(
        &mut child,
        &super::GroupStop::new(WAIT, None, Some(WAIT), PAUSE).with_second_grace(),
    );
    assert_eq!(sent, []);
    assert_eq!(stopped, super::GroupStopped::ReapedElsewhere);
    assert!(spared(second), "the second child of the leader's group");
}

/// A handle that holds its leader's status answers a wait from that status, so a stop that waited
/// through it would return `Reaped`. With valid bounds, the stop returns `ReapedElsewhere`; under
/// a grace or a reap's bound past the clock's range it returns `InvalidInput`, since the stop
/// checks its bounds first. Each of the three stops requests zero signals and makes zero waits
/// through the handle, which still holds the SIGKILL status. A second child remains in the
/// leader's process group across the reap, so the group ID stays in use while the stops run.
#[test]
fn a_leader_reaped_through_its_own_handle_ends_the_stop_with_no_signal_and_no_wait() {
    let mut child = piped("read line");
    let second = beside(&child);
    child.kill().expect("the case kills its leader");
    child.wait().expect("the case reaps its leader");
    let refused = Err(std::io::ErrorKind::InvalidInput);
    for (grace, reap, result) in [
        (WAIT, WAIT, Ok(super::GroupStopped::ReapedElsewhere)),
        (Duration::MAX, WAIT, refused),
        (WAIT, Duration::MAX, refused),
    ] {
        let mut sent = Vec::new();
        let mut record = |_: libc::pid_t, signal: i32| {
            sent.push(signal);
            Ok(true)
        };
        let stop = super::GroupStop::new(grace, None, Some(reap), PAUSE).with_second_grace();
        let (stopped, waits) = waits_of(|| stop_sending(&mut child.child, &stop, &mut record));
        let stopped = stopped.map_err(|error| error.kind());
        assert_eq!(stopped, result, "{grace:?}, {reap:?}");
        assert_eq!(
            (sent.as_slice(), waits),
            (&[][..], (0, 0)),
            "{grace:?}, {reap:?}"
        );
    }
    let status = child.try_wait().expect("the handle holds its status");
    assert_eq!(
        status.and_then(|status| status.signal()),
        Some(libc::SIGKILL)
    );
    assert!(spared(second), "the second child of the leader's group");
}

/// A signal that fails ends the stop with its error after SIGKILL to the group and to the child and the
/// reap; a group with no member at SIGTERM goes on to the reap with no further signal; and a leader that
/// outlives the reap's bound stays unreaped as `Running`.
#[test]
fn a_failed_signal_an_empty_group_and_a_reap_past_its_bound() {
    let mut child = held_ignoring_term();
    let mut sent = Vec::new();
    let mut failing = |at: libc::pid_t, signal: i32| {
        sent.push(signal);
        if signal == libc::SIGTERM {
            return Err(std::io::Error::from_raw_os_error(libc::EPERM));
        }
        group_signal(&child.pinned, at, signal)
    };
    let stop = super::GroupStop::new(WAIT, None, Some(WAIT), PAUSE);
    let error = stop_sending(&mut child.child, &stop, &mut failing).expect_err("the signal fails");
    assert_eq!(error.raw_os_error(), Some(libc::EPERM));
    assert_eq!(sent, [libc::SIGTERM, libc::SIGKILL]);
    assert!(child.pinned.reaped(), "the child is reaped");

    let mut child = Held::new(group_leader("exit 3"));
    let state = super::leader_left_within(child.id(), WAIT, PAUSE, &|| false);
    assert_eq!(state.expect("the state reads"), super::Leader::Exited);
    let mut sent = Vec::new();
    let mut empty = |_: libc::pid_t, signal: i32| {
        sent.push(signal);
        Ok(false)
    };
    let stopped = stop_sending(&mut child, &stop, &mut empty).expect("the stop runs");
    assert_eq!(sent, [libc::SIGTERM]);
    assert!(matches!(stopped, super::GroupStopped::Reaped(status) if status.code() == Some(3)));
    assert!(child.pinned.reaped(), "the stop reaped the leader");

    let mut child = held_ignoring_term();
    let mut times = Vec::new();
    let mut ignored = |_: libc::pid_t, signal: i32| {
        times.push((signal, Instant::now()));
        Ok(true)
    };
    let (grace, bound) = (Duration::from_millis(200), Duration::from_millis(400));
    let stop = super::GroupStop::new(grace, None, Some(bound), PAUSE).with_second_grace();
    let stopped = stop_sending(&mut child, &stop, &mut ignored);
    let returned = Instant::now();
    let running = super::leader(child.id());
    child.kill().expect("the child is killed");
    child.wait().expect("the child is reaped");
    assert_eq!(
        stopped.expect("the stop runs"),
        super::GroupStopped::Running
    );
    assert_eq!(running.expect("the state reads"), super::Leader::Running);
    let signals: Vec<i32> = times.iter().map(|&(signal, _)| signal).collect();
    assert_eq!(signals, [libc::SIGTERM, libc::SIGKILL, libc::SIGKILL]);
    let second = times[2].1.saturating_duration_since(times[1].1);
    assert!(second >= grace, "the second grace lasted {second:?}");
    let reap = returned.saturating_duration_since(times[2].1);
    assert!(reap >= bound, "the reap waited {reap:?}");
}

/// A signal that fails after a wait outside the stop reaped the leader ends the stop with that error and
/// no further signal: the leader's id may by then name another group. The sender reaps the leader
/// when the stop asks for SIGTERM and then sends through [`group_signal`], whose `EPERM` for the
/// reaped leader is the failure. A second child of the case holds the group of the leader's id:
/// SIGTERM or SIGKILL delivered to that group would terminate `second`. [`spared`] confirms that
/// `second` still responds after the stop.
#[test]
fn a_failed_signal_after_a_reap_elsewhere_sends_no_further_signal() {
    let mut child = Held::new(group_leader("exit 0"));
    let second = beside(&child);
    let state = super::leader_left_within(child.id(), WAIT, PAUSE, &|| false);
    assert_eq!(state.expect("the state reads"), super::Leader::Exited);
    let mut sent = Vec::new();
    let mut send = |group: libc::pid_t, signal: i32| {
        sent.push(signal);
        if signal == libc::SIGTERM {
            reap_outside(&child.pinned);
        }
        group_signal(&child.pinned, group, signal)
    };
    let stop = super::GroupStop::new(WAIT, None, Some(WAIT), PAUSE);
    let error = stop_sending(&mut child.child, &stop, &mut send).expect_err("the signal fails");
    assert_eq!(error.raw_os_error(), Some(libc::EPERM));
    assert_eq!(sent, [libc::SIGTERM]);
    assert!(spared(second), "the second child of the leader's group");
}

/// `orphaned_member` starts a leader that ignores SIGTERM, starts one member of its group, which
/// inherits that disposition and runs [`lingering`] on `scratch`, and exits. It returns the leader once
/// it reads as exited, held unreaped, with the watch of the member.
fn orphaned_member(scratch: &Path) -> (Held, Member) {
    let marker = scratch.join("member");
    let started = Instant::now();
    sole_waiter();
    let child = {
        use std::os::unix::process::CommandExt;
        let leader = Command::new("sh")
            .args([
                "-c",
                &format!(
                    "trap '' TERM; ({}) & echo $! > \"$1.tmp\" && mv \"$1.tmp\" \"$1\"",
                    lingering("$2")
                ),
                "sh",
            ])
            .arg(&marker)
            .arg(scratch)
            .process_group(0)
            .spawn();
        Held::new(leader.expect("the leader starts"))
    };
    let pid = child.id();
    let state = super::leader_left_within(pid, WATCH_BEGINS, PAUSE, &|| false);
    assert_eq!(state.expect("the state reads"), super::Leader::Exited);
    let member = std::fs::read_to_string(&marker).expect("the leader wrote its member");
    let member = Member::watch(&pid.to_string(), &member).began(started);
    (child, member)
}

/// A signal that fails while the exited leader is held unreaped still sends SIGKILL to its group before
/// any wait, so a member that ignores SIGTERM is killed by the time the stop returns. The member ends by
/// itself once the scratch directory is gone or after about 120 seconds, so it ends with a failed case
/// too.
#[test]
fn a_failed_signal_while_the_leader_is_a_zombie_still_kills_its_group() {
    let scratch = crate::paths::tests::Scratch::new("zombie-group");
    let (mut child, member) = orphaned_member(&scratch.0);
    let _second = beside(&child);
    let pid = child.id();
    let mut sent = Vec::new();
    let mut send = |group: libc::pid_t, signal: i32| {
        sent.push((signal, super::leader(pid).expect("the state reads")));
        if signal == libc::SIGTERM {
            return Err(std::io::Error::from_raw_os_error(libc::EPERM));
        }
        group_signal(&child.pinned, group, signal)
    };
    let stop = super::GroupStop::new(WAIT, None, Some(WAIT), PAUSE);
    let error = stop_sending(&mut child.child, &stop, &mut send).expect_err("the signal fails");
    let reaped = child.pinned.reaped();
    let killed = member.gone(GONE, LIFETIME);
    assert_eq!(error.raw_os_error(), Some(libc::EPERM));
    assert_eq!(
        sent,
        [
            (libc::SIGTERM, super::Leader::Exited),
            (libc::SIGKILL, super::Leader::Exited)
        ]
    );
    assert_eq!(killed, Ok(()), "the member is killed");
    assert!(reaped, "the stop reaped the leader before it returned");
    assert!(
        matches!(child.try_wait(), Ok(Some(status)) if status.code() == Some(0)),
        "the leader exited with 0"
    );
}

/// The sender sends SIGKILL to the group through [`group_signal`] and, where the group took it,
/// reaps the leader when the stop asks for SIGTERM. The test keeps a second child in the leader's
/// group unreaped past the stop, so the group's id stays in use while the stop's waits run on it.
#[test]
fn a_leader_reaped_outside_the_stop_during_a_grace_ends_the_stop_with_no_further_signal() {
    let mut child = piped("read line");
    let _second = beside(&child);
    let mut sent = Vec::new();
    let mut send = |group: libc::pid_t, signal: i32| {
        sent.push(signal);
        if signal != libc::SIGTERM {
            return Ok(true);
        }
        let mut real = |group, signal| group_signal(&child.pinned, group, signal);
        reaped_where_taken(&child.pinned, group, libc::SIGKILL, &mut real)
    };
    let stop = super::GroupStop::new(WAIT, None, Some(WAIT), PAUSE).with_second_grace();
    let stopped = stop_sending(&mut child.child, &stop, &mut send);
    assert_eq!(sent, [libc::SIGTERM]);
    assert_eq!(
        stopped.expect("the stop runs"),
        super::GroupStopped::ReapedElsewhere
    );
}

/// The sender forwards each signal through [`group_signal`] and reaps the leader after a SIGKILL
/// that the group took. The test keeps a second child in the leader's group unreaped past the
/// stop, so the group's id stays in use while the stop's reap waits on it.
#[test]
fn a_leader_reaped_outside_the_stop_after_its_last_signal_ends_the_stop_with_no_further_signal() {
    let mut child = held_ignoring_term();
    let _second = beside(&child);
    let mut sent = Vec::new();
    let mut send = |group: libc::pid_t, signal: i32| {
        sent.push(signal);
        let mut real = |group, signal| group_signal(&child.pinned, group, signal);
        if signal != libc::SIGKILL {
            return real(group, signal);
        }
        reaped_where_taken(&child.pinned, group, signal, &mut real)
    };
    let brief = Duration::from_millis(50);
    let stop = super::GroupStop::new(brief, None, Some(WAIT), PAUSE);
    let stopped = stop_sending(&mut child.child, &stop, &mut send);
    assert_eq!(sent, [libc::SIGTERM, libc::SIGKILL]);
    assert_eq!(
        stopped.expect("the stop runs"),
        super::GroupStopped::ReapedElsewhere
    );
}

/// What [`stopped_in_this_group`] reports of its stop.
struct Unled {
    stopped: std::io::Result<super::GroupStopped>,
    /// Each signal request: the group, the signal and the answer of the child's identity at the
    /// request.
    sent: Vec<(libc::pid_t, i32, Option<super::Held>)>,
    /// The last end that the child's identity answered to the stop.
    ended: Option<i32>,
    /// The stop's polls and blocking waits through the child's handle.
    waits: (usize, usize),
    /// What the child's pin read when the stop returned.
    reaped: bool,
    pid: libc::pid_t,
}

/// `stopped_in_this_group` starts `script` as a child in this process's group, so the stop
/// refuses the child's record. When `code` is `Some`, the helper checks the child's exit status
/// against `code` before calling `stop_with`. The sender records each request and returns
/// `Ok(false)`. The child's identity answers the stop and sends SIGKILL to the child. The case
/// uses two observations after the stop: the pin reports the reap, and the identity's last answer
/// of an end carries the status.
fn stopped_in_this_group(script: &str, code: Option<i32>) -> Unled {
    sole_waiter();
    let child = Command::new("sh")
        .args(["-c", script])
        .env_remove("TMOUT")
        .stdin(std::process::Stdio::piped())
        .spawn();
    let mut child = Held::new(child.expect("the child starts"));
    let pid = pid_of(&child);
    if let Some(code) = code {
        assert_eq!(held_ended(child.id()), super::Held::Ended(code));
    }
    let leader = identity(&child);
    let (mut sent, mut ended) = (Vec::new(), None);
    let mut undelivered = |group: libc::pid_t, signal: i32| {
        sent.push((group, signal, leader.state(super::Asked::Now).ok()));
        Ok(false)
    };
    let mut ask = |asked| {
        let answer = leader.state(asked)?;
        if let super::Held::Ended(code) = answer {
            ended = Some(code);
        }
        Ok(answer)
    };
    let stop = super::GroupStop::new(WAIT, None, Some(WAIT), PAUSE);
    let procfs = Path::new("/proc");
    let mut kill = || leader.kill();
    let handle = &mut child.child;
    let (stopped, waits) =
        waits_of(|| super::stop_with(handle, &stop, procfs, &mut undelivered, &mut ask, &mut kill));
    let reaped = child.pinned.reaped();
    Unled {
        stopped,
        sent,
        ended,
        waits,
        reaped,
        pid,
    }
}

/// A child that runs in this process's group has a record the stop refuses with `InvalidData`.
/// The cleanup requests SIGKILL for the group of the child's id while the child runs, sends the
/// child SIGKILL through its identity and reaps it before the stop returns.
#[test]
fn a_failed_read_of_the_state_kills_and_reaps_the_child_itself() {
    let left = stopped_in_this_group("read line", None);
    let error = left.stopped.expect_err("the child leads no group");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    let running = Some(super::Held::Running);
    assert_eq!(left.sent, [(left.pid, libc::SIGKILL, running)]);
    assert!(left.reaped, "the stop reaped the child before it returned");
    assert_eq!(left.waits, (1, 0), "the reap through the handle");
    assert_eq!(left.ended, Some(-libc::SIGKILL), "the child's end");
}

/// A read of the state that fails while the exited child is held unreaped requests SIGKILL for the
/// group identified by the child's PID before reaping releases that PID for reuse. The signal
/// callback reports that it did not deliver SIGKILL. At the signal request, the callback reads
/// `Held::Ended(3)` from the child's identity.
#[test]
fn a_failed_read_of_the_state_of_an_exited_child_kills_its_group_before_the_reap() {
    let left = stopped_in_this_group("exit 3", Some(3));
    let error = left.stopped.expect_err("the child leads no group");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    let exited = Some(super::Held::Ended(3));
    assert_eq!(left.sent, [(left.pid, libc::SIGKILL, exited)]);
    assert!(left.reaped, "the stop reaped the child before it returned");
    assert_eq!(left.waits, (1, 0), "the reap through the handle");
    assert_eq!(left.ended, Some(3), "the child's end");
}

/// Why a read of a member's record leaves the member counted as present.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Stays {
    /// The member has not exited: the state, the process group and the thread count its record holds.
    Runs {
        state: String,
        group: i64,
        threads: u64,
    },
    /// The read shows neither a process that runs nor one that exited: it failed with an error other than
    /// `ESRCH`, or its record holds no state of one letter, no process group or no thread count.
    Unread(String),
    /// The exit was first seen this long after the watch began, at or past the lifetime the caller gave
    /// the member, so the member may have ended by itself.
    Late(Duration),
}

/// `exited` judges `stat`, one read of a member's `/proc/<pid>/stat` record through the descriptor its
/// watch holds. The member has exited where the read fails with `ESRCH`, the process is released; where
/// the state is `X`, its reaper is releasing it; or where the state is `Z` with at most one thread, it
/// waits for its reaper. A `Z` with further threads is a main thread that ended while the others run.
/// The state follows the last `)`, because a command name can hold spaces, parentheses and bytes that
/// are no UTF-8; the process group and the thread count are the second and the seventeenth field after
/// it. A record read while its process is released holds `X` with the group `-1` and no thread. An `X`
/// shows the exit of a process whose threads call no `exec`: where another thread than the main one
/// calls `exec`, the main thread's record can read `X` while the process runs on.
///
/// # Errors
///
/// [`Stays::Runs`] or [`Stays::Unread`], with what the read showed.
fn exited(stat: std::io::Result<Vec<u8>>) -> Result<(), Stays> {
    let stat = match stat {
        Ok(stat) => stat,
        Err(error) if error.raw_os_error() == Some(libc::ESRCH) => return Ok(()),
        Err(error) => return Err(Stays::Unread(error.to_string())),
    };
    let unread = || Stays::Unread(format!("the record {:?}", String::from_utf8_lossy(&stat)));
    let close = stat
        .iter()
        .rposition(|&byte| byte == b')')
        .ok_or_else(unread)?;
    let rest = std::str::from_utf8(&stat[close + 1..]).map_err(|_| unread())?;
    let fields: Vec<&str> = rest.split_ascii_whitespace().collect();
    let (Some(&state), Some(group), Some(threads)) = (
        fields
            .first()
            .filter(|state| state.len() == 1 && state.as_bytes()[0].is_ascii_alphabetic()),
        fields.get(2).and_then(|group| group.parse::<i64>().ok()),
        fields.get(17).and_then(|count| count.parse::<u64>().ok()),
    ) else {
        return Err(unread());
    };
    if state == "X" || (state == "Z" && threads <= 1) {
        return Ok(());
    }
    Err(Stays::Runs {
        state: state.to_owned(),
        group,
        threads,
    })
}

/// The time a member of a stopped group is given to exit: a margin over the moment SIGKILL ends a process
/// on a loaded host.
const GONE: Duration = Duration::from_secs(30);

/// The age of a watch below which an exit is the stop's: each fixture's member ends by itself once its
/// scratch directory is gone or 120 seconds after its start, and a watch begins within 30 seconds of it.
const LIFETIME: Duration = Duration::from_secs(80);

/// [`lingering`] takes at least `MEMBER_ENDS` to complete its loop while its directory exists.
pub(crate) const MEMBER_ENDS: Duration = Duration::from_secs(120);

/// `WATCH_BEGINS` bounds the startup wait before a case watches a member.
pub(crate) const WATCH_BEGINS: Duration = Duration::from_secs(30);

// While the scratch directory exists, a member that completes its loop has a watch age of at least
// `MEMBER_ENDS - WATCH_BEGINS` if the watch began within `WATCH_BEGINS` of startup. `LIFETIME` stays
// below that age.
const _: () = assert!(LIFETIME.as_millis() + WATCH_BEGINS.as_millis() < MEMBER_ENDS.as_millis());

/// The fixture member exits when `directory` disappears or the loop completes [`MEMBER_ENDS`] of
/// sleeps.
pub(crate) fn lingering(directory: &str) -> String {
    let rounds = MEMBER_ENDS.as_millis() / 100;
    format!(
        "n=0; while [ -d \"{directory}\" ] && [ $n -lt {rounds} ]; do sleep 0.1; n=$((n+1)); done"
    )
}

/// The worker ignores SIGTERM; the leader ignores SIGTERM when `leader_ignores_term` is true. Both run
/// [`lingering`] on the marker directory, the script's first argument.
pub(crate) fn group_script(leader_ignores_term: bool) -> String {
    let trap = if leader_ignores_term {
        "trap '' TERM; "
    } else {
        ""
    };
    let linger = lingering("$1");
    format!(
        "{trap}sh -c 'trap \"\" TERM; echo $$ > \"$1/worker\"; {linger}' sh \"$1\" & \
         n=0; while [ ! -s \"$1/worker\" ]; do \
         if [ ! -d \"$1\" ] || [ $n -ge 2400 ]; then exit 1; fi; sleep 0.05; n=$((n+1)); done; \
         echo $$ > \"$1/leader\"; {linger}"
    )
}

/// `gone_within` calls `probe` every 10 ms until one call returns `Ok` or a call that began at or past
/// `limit` has returned, and returns that call's result: the read that ends the poll is the read that
/// decides, and a member counts as staying only by a read begun once the limit has passed.
fn gone_within(limit: Duration, mut probe: impl FnMut() -> Result<(), Stays>) -> Result<(), Stays> {
    let start = Instant::now();
    loop {
        let last = start.elapsed() >= limit;
        match probe() {
            Err(_) if !last => std::thread::sleep(
                limit
                    .saturating_sub(start.elapsed())
                    .min(Duration::from_millis(10)),
            ),
            seen => return seen,
        }
    }
}

/// A member of a process group, watched from a moment at which it runs. The watch holds the member's
/// `/proc/<pid>/stat` record open and reads it through that descriptor alone, which names the process
/// that was opened: once that process is released the read fails with `ESRCH`, whatever process holds
/// its id by then.
pub(crate) struct Member {
    pid: u32,
    stat: std::fs::File,
    since: Instant,
}

impl Member {
    /// `watch` begins the watch of the process `pid`, which runs in the process group `group`. Each id is
    /// a decimal number that may end in white space, as the line of a marker file does.
    ///
    /// # Panics
    ///
    /// The watch is refused as [`Member::watch_under`] states.
    pub(crate) fn watch(group: &str, pid: &str) -> Self {
        Self::watch_under(Path::new("/proc"), std::process::id(), group, pid)
            .unwrap_or_else(|refused| panic!("{refused}"))
    }

    /// `started` marks the fixture's start.
    ///
    /// # Panics
    ///
    /// `began` panics when the watch opened [`WATCH_BEGINS`] or more after `started`.
    pub(crate) fn began(self, started: Instant) -> Self {
        let age = self.since.saturating_duration_since(started);
        assert!(
            age < WATCH_BEGINS,
            "the watch of {} began {age:?} after its fixture's start",
            self.pid
        );
        self
    }

    /// `watch_under` is [`Member::watch`] with `root` as the procfs and `own` as this process's id.
    ///
    /// # Errors
    ///
    /// An id is no positive decimal number; `root` shows another PID namespace than this process's; the
    /// record cannot be opened; or its first read shows no process that runs in `group`.
    fn watch_under(root: &Path, own: u32, group: &str, pid: &str) -> Result<Self, String> {
        let id = |text: &str| {
            let digits = text.trim_end();
            Some(digits)
                .filter(|digits| digits.bytes().all(|byte| byte.is_ascii_digit()))
                .and_then(|digits| digits.parse::<u32>().ok())
                .filter(|&id| id > 0)
                .ok_or_else(|| format!("{text:?} is no process id"))
        };
        let (group, pid) = (id(group)?, id(pid)?);
        super::own_view(root, own).map_err(|error| error.to_string())?;
        let path = root.join(pid.to_string()).join("stat");
        let stat =
            std::fs::File::open(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        let member = Self {
            pid,
            stat,
            since: Instant::now(),
        };
        match member.left() {
            Err(Stays::Runs { group: named, .. }) if named == i64::from(group) => Ok(member),
            seen => Err(format!(
                "{pid} is no running member of the group {group}: {seen:?}"
            )),
        }
    }

    /// `left` judges one read of the open record with [`exited`]. One call reads a whole record, which
    /// is shorter than the buffer; a record that fills the buffer is unread.
    pub(crate) fn left(&self) -> Result<(), Stays> {
        use std::os::unix::fs::FileExt;
        let mut record = vec![0; 4096];
        let read = loop {
            match self.stat.read_at(&mut record, 0) {
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                read => break read,
            }
        };
        exited(read.and_then(|length| {
            if length == record.len() {
                return Err(std::io::Error::other("a record of 4096 bytes or more"));
            }
            record.truncate(length);
            Ok(record)
        }))
    }

    /// `gone` polls [`Member::left`] as [`gone_within`] does for up to `limit`, and counts an exit first
    /// seen once the watch is `lifetime` old as [`Stays::Late`].
    fn gone(&self, limit: Duration, lifetime: Duration) -> Result<(), Stays> {
        gone_within(limit, || self.left())?;
        Some(self.since.elapsed())
            .filter(|&age| age >= lifetime)
            .map_or(Ok(()), |age| Err(Stays::Late(age)))
    }

    /// `assert_gone` asserts that the member, named `what`, has exited within [`GONE`] and before its
    /// watch is [`LIFETIME`] old, with the last read in the failure.
    pub(crate) fn assert_gone(&self, what: &str) {
        if let Err(seen) = self.gone(GONE, LIFETIME) {
            panic!("{what} {} stays: {seen:?}", self.pid);
        }
    }
}

/// `worker_group` starts a group leader that writes `leader` once a worker of its group, which ignores
/// SIGTERM, has written its pid to `worker`, and returns the leader with the watch of the worker. The
/// leader keeps SIGTERM's default action unless `leader_ignores_term`. Each loop of the two ends once
/// `marker` is gone or after about 120 seconds, and the leader exits without its marker where the
/// worker's never appears, so a case that fails leaves no process past its scratch directory. The
/// leader is [`Held`] from its spawn, so a failure here or in the case, ahead of the stop that reaps
/// the leader, leaves no child unreaped.
fn worker_group(marker: &Path, leader_ignores_term: bool) -> (Held, Member) {
    let script = group_script(leader_ignores_term);
    let start = Instant::now();
    sole_waiter();
    let child = {
        use std::os::unix::process::CommandExt;
        let leader = Command::new("sh")
            .args(["-c", &script, "sh"])
            .arg(marker)
            .process_group(0)
            .spawn();
        Held::new(leader.expect("the leader starts"))
    };
    while !marker.join("leader").exists() {
        assert!(
            start.elapsed() < WATCH_BEGINS,
            "the group stands within {WATCH_BEGINS:?}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let worker = std::fs::read_to_string(marker.join("worker")).expect("the worker wrote its pid");
    let worker = Member::watch(&child.id().to_string(), &worker).began(start);
    (child, worker)
}

/// A handled signal recorded as the stop begins, after a deadline (no delivery spent) or after the
/// delivery that ended a wait, or recorded just before the stop's SIGKILL, leaves no member of the group
/// running: the worker ignores SIGTERM, so only the SIGKILL ends it. Where the signal is recorded as the
/// stop begins the leader ignores SIGTERM too, so only the deliveries passing the spent ones end the 45 s
/// grace before 20 s; the stop reaps the leader.
#[test]
fn a_signal_during_the_stop_still_ends_the_whole_group() {
    for (at, spent) in [("stop", 0), ("stop", 1), ("kill", 0)] {
        let scratch = crate::paths::tests::Scratch::new("stop-signal");
        let (mut child, worker) = worker_group(&scratch.0, at == "stop");
        let interrupt = Interrupt::new();
        if spent == 1 {
            interrupt.record(libc::SIGINT);
        }
        let ends = || interrupt.deliveries() > spent;
        let mut fired = false;
        let mut send = |group: libc::pid_t, signal: i32| {
            let begins = at == "stop" && signal == libc::SIGTERM;
            let kills = at == "kill" && signal == libc::SIGKILL;
            if !fired && (begins || kills) {
                fired = true;
                interrupt.record(libc::SIGTERM);
            }
            group_signal(&child.pinned, group, signal)
        };
        let stop = super::GroupStop::new(Duration::from_secs(45), Some(&ends), None, PAUSE);
        let start = Instant::now();
        let stopped = stop_sending(&mut child.child, &stop, &mut send).expect("the stop runs");
        assert!(fired, "{at}: the signal was delivered");
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "{at}: the stop took {:?}",
            start.elapsed()
        );
        assert!(
            matches!(stopped, super::GroupStopped::Reaped(_)),
            "{at}: {stopped:?}"
        );
        assert!(child.pinned.reaped(), "{at}: the stop reaped the leader");
        worker.assert_gone(&format!("{at}, {spent}: the worker"));
    }
}

/// The record keeps the first signal and counts each delivery; a hold nests, only the outermost
/// release reports a recorded signal, and a dropped hold ends as a released one does.
#[test]
fn a_hold_nests_and_its_outermost_release_reports_the_first_signal() {
    let interrupt = Interrupt::new();
    {
        let quiet = interrupt.hold();
        assert!(interrupt.held());
        assert_eq!(quiet.release(), Ok(()));
    }
    assert!(!interrupt.held());
    let outer = interrupt.hold();
    let inner = interrupt.hold();
    interrupt.record(libc::SIGTERM);
    assert_eq!(inner.release(), Ok(()), "a nested release reports nothing");
    assert!(interrupt.held());
    interrupt.record(libc::SIGHUP);
    assert_eq!(interrupt.deliveries(), 2);
    assert_eq!(outer.release(), Err(Interrupted(libc::SIGTERM)));
    assert!(!interrupt.held());
    drop(interrupt.hold());
    assert!(!interrupt.held(), "a dropped hold ends");
}

const BLOCKED_ROLE: &str = "KESTRIKE_PROCESS_BLOCKED_ROLE";

/// `pending` holds where `signal` is pending for the calling thread or the process.
fn pending(signal: i32) -> bool {
    // SAFETY: all-zero bytes are a valid `sigset_t`, which `sigpending` overwrites and `sigismember` then
    // reads; `set` outlives both calls.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        assert_eq!(libc::sigpending(&mut set), 0);
        libc::sigismember(&set, signal) == 1
    }
}

/// `mask_holds` holds where `signal` is blocked in the calling thread.
fn mask_holds(signal: i32) -> bool {
    // SAFETY: a null new set makes `pthread_sigmask` only write the current mask into `set`, which all-zero
    // bytes initialize, `sigismember` then reads, and which outlives the calls.
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        assert_eq!(
            libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), &mut set),
            0
        );
        libc::sigismember(&set, signal) == 1
    }
}

/// A SIGHUP sent to the thread while the handled signals are blocked stays pending and unrecorded, and the
/// handler records it once the mask is set back; the mask set back is the one the thread held before, so
/// SIGINT, blocked before, stays blocked. The handlers stand in this test executable started again in a
/// role with SIGHUP at its default, so the other tests keep their dispositions; the role's own exit code
/// tells its checks from a filter that matched no test. The role's output is captured, since its test
/// harness prints the start of a result line and the role exits before the line ends; a failure shows
/// both of the role's streams.
#[test]
fn a_blocked_signal_is_recorded_once_the_mask_is_set_back() {
    if started_again(BLOCKED_ROLE).is_some() {
        super::install_handlers().expect("the handlers stand");
        // SAFETY: `sigemptyset` initializes the set before `sigaddset` and `pthread_sigmask` read it.
        unsafe {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGINT);
            assert_eq!(
                libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()),
                0
            );
        }
        let inside = super::blocked(|| {
            // SAFETY: `pthread_self` names the calling thread, which runs, and `pthread_kill` sends it a
            // signal; neither touches memory of the caller.
            let sent = unsafe { libc::pthread_kill(libc::pthread_self(), libc::SIGHUP) };
            (
                sent,
                pending(libc::SIGHUP),
                super::INTERRUPT.deliveries(),
                mask_holds(libc::SIGHUP),
            )
        })
        .expect("the mask changes");
        let after = (
            super::INTERRUPT.deliveries(),
            super::INTERRUPT.recorded(),
            mask_holds(libc::SIGHUP),
            mask_holds(libc::SIGINT),
        );
        let held = inside == (0, true, 0, true) && after == (1, Some(libc::SIGHUP), false, true);
        if !held {
            eprintln!("inside the block {inside:?}, after it {after:?}");
        }
        std::process::exit(if held { 42 } else { 3 });
    }
    let name = module_path!()
        .split_once("::")
        .map_or("", |(_, rest)| rest)
        .to_owned()
        + "::a_blocked_signal_is_recorded_once_the_mask_is_set_back";
    let mut role = Command::new(std::env::current_exe().expect("the test executable"));
    role.args([name.as_str(), "--exact", "--nocapture", "--test-threads=1"]);
    let start = Start::of(&mut role, BLOCKED_ROLE);
    // SAFETY: the hook runs in the forked child before `exec` and calls only `signal`, `sigemptyset`,
    // `sigaddset` and `pthread_sigmask`, which are async-signal-safe, on a local set.
    unsafe {
        use std::os::unix::process::CommandExt;
        role.pre_exec(|| {
            libc::signal(libc::SIGHUP, libc::SIG_DFL);
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGHUP);
            libc::pthread_sigmask(libc::SIG_UNBLOCK, &set, std::ptr::null_mut());
            Ok(())
        });
    }
    let output = role.output().expect("the role runs");
    assert_eq!(
        output.status.code(),
        Some(42),
        "the role ran and its checks held: {:?}\n{}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    start.expect_taken();
}

#[test]
fn the_blocked_role_runs_only_with_the_token_of_its_start() {
    runs_its_own_rows(
        module_path!(),
        "a_blocked_signal_is_recorded_once_the_mask_is_set_back",
        BLOCKED_ROLE,
        &[],
        1,
    );
}

/// Holds released out of the order they started end as nested holds do: the release that ends the last
/// standing hold reports the recorded signal, and the earlier release reports nothing.
#[test]
fn the_release_that_ends_the_last_hold_reports_the_signal() {
    let interrupt = Interrupt::new();
    let outer = interrupt.hold();
    let inner = interrupt.hold();
    interrupt.record(libc::SIGTERM);
    assert_eq!(outer.release(), Ok(()), "a hold still stands");
    assert!(interrupt.held());
    assert_eq!(inner.release(), Err(Interrupted(libc::SIGTERM)));
    assert!(!interrupt.held());
}

/// A body that panics under the block leaves the calling thread's mask as it was before the block.
#[test]
fn a_panic_under_the_block_sets_the_mask_back() {
    let before = mask_holds(libc::SIGHUP);
    let unwound = std::panic::catch_unwind(|| super::blocked(|| panic!("the body panics")));
    assert!(unwound.is_err());
    assert_eq!(mask_holds(libc::SIGHUP), before);
    assert!(!before, "the test thread starts with SIGHUP unblocked");
}

/// The times the calling thread has given up its processor to wait, as the kernel counts them. A
/// sleep of the thread raises the count. A thread that the host takes off its processor while it
/// can run is counted apart, so the count stands still across code that makes no call that waits.
fn waits() -> i64 {
    let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
    // SAFETY: `usage` is writable, aligned storage for one `rusage`, and a zero return means
    // `getrusage` filled it.
    let usage = unsafe {
        assert_eq!(libc::getrusage(libc::RUSAGE_THREAD, usage.as_mut_ptr()), 0);
        usage.assume_init()
    };
    usage.ru_nvcsw
}

/// The most counted calls that a case takes for one whose spans hold no wait of its thread.
const LOOKS: usize = 32;

/// A wait whose cutoff has passed reads the leader's state once, pauses at no point and returns
/// what it read, whatever budget a fresh clock would grant, so a budget counted from an earlier
/// reading adds no time back. The case holds the return to counts and to no count of seconds:
/// how long the one read takes is the host's to decide, and beside other cases no bound of
/// seconds holds for it.
///
/// The counts are taken on `left_while`, the wait that `leader_left_by` runs, given the time
/// left to the cutoff and the read of `/proc` as `leader_left_by` gives them, with the read
/// counted. A pause is a sleep of the calling thread, so the case reads [`waits`] at the entry,
/// at the start and the end of the read, and at the return: a rise ahead of the read or behind
/// it is a pause there, and the read's own waits in the kernel stay out of both. The counts see
/// a sleep alone: a wait that spins on its processor ahead of the read or behind it raises
/// neither and passes. The thread can
/// also give up its processor where the wait asks for no pause, as at a page the kernel brings
/// in. A pause of the wait comes with every call and such a wait of the kernel's does not, so
/// behind a first call the case takes the counted call up to [`LOOKS`] times and holds the
/// first whose two spans stand still, or the last. The spans alone are taken again: every call,
/// the first among them, is held to its one read, to the state it returns and to the
/// unconsulted predicate. The leader runs, so the passed cutoff alone ends the wait.
///
/// `leader_left_by` itself then answers `Running` for that leader with its predicate
/// unconsulted: a wait that consults `ended` went on past its first read. The case ends the
/// leader and holds it unreaped, where `leader_left_by` answers `Exited`: that answer comes from
/// a read alone, and a wait that answers a passed cutoff with no read says `Running`.
///
/// The leader sleeps an hour and stands under the module's guard from its start, so a call that
/// fails ahead of the case's own kill leaves no sleeper: the guard ends and reaps it.
#[test]
fn a_wait_to_a_passed_cutoff_returns_at_once() {
    let mut child = Held::new(group_leader("exec sleep 3600"));
    let (pid, own) = (child.id(), std::process::id());
    let cutoff = Instant::now().checked_sub(Duration::from_secs(1));
    let counted = || {
        let reads = std::cell::Cell::new(0);
        let read = std::cell::Cell::new(None);
        let consulted = std::cell::Cell::new(false);
        let ended = || {
            consulted.set(true);
            true
        };
        let entered = waits();
        let state = super::left_while(&super::until(cutoff), PAUSE, &ended, || {
            let began = waits();
            reads.set(reads.get() + 1);
            let state = super::leader_under(Path::new("/proc"), pid, own);
            read.set(Some((began, waits())));
            state
        });
        let returned = waits();
        let (began, done) = read.get().expect("the wait reads the leader");
        let pauses = (began - entered, returned - done);
        (state.ok(), reads.get(), pauses, consulted.get())
    };
    let mut pauses = None;
    for look in 0..=LOOKS {
        let (state, reads, spans, consulted) = counted();
        assert_eq!(
            (state, reads, consulted),
            (Some(super::Leader::Running), 1, false),
            "the state, the reads and the predicate of call {look}"
        );
        if look > 0 {
            pauses = Some(spans);
            if spans == (0, 0) {
                break;
            }
        }
    }
    let consulted = std::cell::Cell::new(false);
    let ended = || {
        consulted.set(true);
        true
    };
    let running = super::leader_left_by(pid, cutoff, PAUSE, &ended);
    child.kill().expect("the child is killed");
    let held = waitable(libc::pid_t::try_from(pid).expect("a process id"), true);
    let exited = super::leader_left_by(pid, cutoff, PAUSE, &ended);
    child.wait().expect("the child is reaped");
    assert_eq!(
        pauses,
        Some((0, 0)),
        "the pauses ahead of the read and behind it"
    );
    assert_eq!(running.expect("the state reads"), super::Leader::Running);
    assert_eq!(held, Some(true), "the case holds the ended leader unreaped");
    assert_eq!(exited.expect("the state reads"), super::Leader::Exited);
    assert!(
        !consulted.get(),
        "the wait went on past its first read of a passed cutoff"
    );
}

/// A wait to a passed cutoff calls its step once and returns that step's `None` without consulting its
/// `ended` predicate.
#[test]
fn a_wait_to_a_passed_cutoff_calls_its_step_once() {
    let calls = std::cell::Cell::new(0);
    let cutoff = Instant::now().checked_sub(Duration::from_secs(1));
    let ended = || -> bool { panic!("the predicate is consulted past the cutoff") };
    let got: std::io::Result<Option<()>> = super::polled_until(cutoff, PAUSE, &ended, || {
        calls.set(calls.get() + 1);
        Ok(None)
    });
    assert!(matches!(got, Ok(None)), "{got:?}");
    assert_eq!(calls.get(), 1);
}

#[test]
fn a_sigchld_action_that_auto_reaps_children_is_refused() {
    use super::{SIGCHLD_IGNORED, SIGCHLD_NOCLDWAIT, sigchld_refusal};
    assert_eq!(
        sigchld_refusal(libc::SIG_IGN, 0),
        Err(SIGCHLD_IGNORED.to_owned())
    );
    assert_eq!(
        sigchld_refusal(libc::SIG_DFL, libc::SA_NOCLDWAIT),
        Err(SIGCHLD_NOCLDWAIT.to_owned())
    );
    assert_eq!(
        sigchld_refusal(libc::SIG_IGN, libc::SA_NOCLDWAIT),
        Err(SIGCHLD_IGNORED.to_owned())
    );
    assert_eq!(sigchld_refusal(libc::SIG_DFL, libc::SA_RESTART), Ok(()));
}

/// A read that returns the stat line of the command `name` in `state`, a child of process 1 in the
/// process group `group` with `threads` threads.
fn record(name: &[u8], state: &str, group: i64, threads: u32) -> std::io::Result<Vec<u8>> {
    let mut line = b"12 (".to_vec();
    line.extend_from_slice(name);
    let fields = format!(
        ") {state} 1 {group} {group} 0 -1 4194560 0 0 0 0 0 0 0 0 20 0 {threads} 0 91 0 0\n"
    );
    line.extend_from_slice(fields.as_bytes());
    Ok(line)
}

fn failed(code: i32) -> std::io::Result<Vec<u8>> {
    Err(std::io::Error::from_raw_os_error(code))
}

/// One read shows an exit where the process is released, reads `X` or reads `Z` with one thread. A state
/// of a process that runs, whatever its group and its name's bytes, and a `Z` whose other threads run
/// leave the member present with what the record holds. A read that fails for another reason and a
/// record with no state of one letter, no numeric group or no numeric thread count are unread.
#[test]
fn a_read_counts_as_an_exit_only_where_it_shows_one() {
    let exits = [
        ("a released process", failed(libc::ESRCH)),
        ("a zombie", record(b"sh", "Z", 40, 1)),
        ("a task being released", record(b"sh", "X", 40, 1)),
        (
            "a task whose release took its group",
            record(b"sh", "X", -1, 0),
        ),
        (
            "a zombie whose name is no UTF-8",
            record(b"\xff) S (", "Z", 40, 1),
        ),
    ];
    for (name, stat) in exits {
        assert_eq!(exited(stat), Ok(()), "{name}");
    }
    let runs = |state: &str, group, threads| {
        Err(Stays::Runs {
            state: state.to_owned(),
            group,
            threads,
        })
    };
    for state in ["R", "S", "D", "T", "t", "I"] {
        assert_eq!(exited(record(b"sh", state, 40, 1)), runs(state, 40, 1));
    }
    let present = [
        (
            "a main thread that ended while another runs",
            record(b"sh", "Z", 40, 2),
            runs("Z", 40, 2),
        ),
        (
            "a name that holds a state",
            record(b"a) Z (b", "S", 40, 1),
            runs("S", 40, 1),
        ),
        (
            "a name that is no UTF-8 and holds a state",
            record(b"\xff) Z (", "S", 41, 3),
            runs("S", 41, 3),
        ),
    ];
    for (name, stat, expected) in present {
        assert_eq!(exited(stat), expected, "{name}");
    }
    let text = |record: &str| Ok(record.as_bytes().to_vec());
    let cut = |from: &str, to: &str| {
        let whole = record(b"sh", "S", 40, 1).expect("a record");
        text(&String::from_utf8(whole).expect("ASCII").replace(from, to))
    };
    let unread = [
        ("no such file", failed(libc::ENOENT)),
        ("too many open files", failed(libc::EMFILE)),
        ("a refused read", failed(libc::EACCES)),
        ("an empty record", text("")),
        ("a record with no command name", text("12 S 1 40 40")),
        ("a record cut after its parent", text("12 (sh) S 1")),
        ("a cut record of a task being released", text("12 (sh) X")),
        ("a state of two letters", cut(") S ", ") SS ")),
        ("a state that is no letter", cut(") S ", ") ? ")),
        ("a group that is no number", cut(" 40 40 ", " ? 40 ")),
        (
            "a thread count that is no number",
            cut(" 20 0 1 ", " 20 0 one "),
        ),
        ("a byte that is no UTF-8 after the name", {
            let mut whole = record(b"sh", "S", 40, 1).expect("a record");
            let close = whole.iter().rposition(|&byte| byte == b')');
            whole[close.expect("a name") + 4] = 0xff;
            Ok(whole)
        }),
    ];
    for (name, stat) in unread {
        let seen = exited(stat);
        assert!(matches!(seen, Err(Stays::Unread(_))), "{name}: {seen:?}");
    }
}

/// The read that first shows an exit ends the poll and decides it, and no further read is made: a member
/// whose record reads `Z`, then `X`, then is released counts as gone at whichever of the three a poll
/// meets first. A member that runs at a limit already passed is reported by that one read, and a read
/// that began before the limit and showed the member running is followed by one more, which decides.
#[test]
fn the_first_read_that_shows_an_exit_ends_the_poll_and_decides_it() {
    let stat = |state: &str| match state {
        "" => failed(libc::ESRCH),
        state => record(b"sh", state, 40, 1),
    };
    let rows: [(&[&str], usize); 6] = [
        (&["Z", "X", ""], 1),
        (&["X", ""], 1),
        (&[""], 1),
        (&["S", "Z", "X"], 2),
        (&["S", "X", ""], 2),
        (&["R", "S", "", "S"], 3),
    ];
    for (states, reads) in rows {
        let mut made = 0;
        let seen = gone_within(GONE, || {
            made += 1;
            exited(stat(states[made - 1]))
        });
        assert_eq!((seen, made), (Ok(()), reads), "{states:?}");
    }
    let mut made = 0;
    let seen = gone_within(Duration::ZERO, || {
        made += 1;
        exited(stat("S"))
    });
    assert!(
        matches!(&seen, Err(Stays::Runs { state, group: 40, threads: 1 }) if state == "S"),
        "{seen:?}"
    );
    assert_eq!(made, 1, "a limit that has passed leaves one read");
    let mut made = 0;
    let seen = gone_within(Duration::from_millis(20), || {
        made += 1;
        if made == 1 {
            std::thread::sleep(Duration::from_millis(40));
            return exited(stat("S"));
        }
        exited(stat(""))
    });
    assert_eq!(
        (seen, made),
        (Ok(()), 2),
        "a read begun before the limit does not decide that the member stays"
    );
}

/// A watch begins on a process that runs in the named group, read in this process's own view of the
/// process ids, and on nothing else: an id that is no positive decimal number, a procfs of another PID
/// namespace, no record, a record of another group and a record of an exited process are each refused.
/// Reads through the watch follow the one record it opened.
#[test]
fn a_watch_begins_only_on_a_running_member_of_its_group_in_this_view() {
    let scratch = crate::paths::tests::Scratch::new("watch");
    let root = &scratch.0;
    std::fs::create_dir(root.join("self")).expect("made");
    std::fs::create_dir(root.join("12")).expect("made");
    let view = |text: &str| std::fs::write(root.join("self/status"), text).expect("written");
    let shows = |state: &str, group: u32, threads: u32| {
        let line = stat_line("sh", &stat_fields(state, 1, group, threads));
        std::fs::write(root.join("12/stat"), line).expect("written");
    };
    let watch = |group: &str, pid: &str| Member::watch_under(root, 40, group, pid);
    let refused = |group: &str, pid: &str| watch(group, pid).err().unwrap_or_default();
    view("NStgid:\t40\n");
    shows("S", 7, 1);
    let member = watch("7\n", "12\n").expect("ids in the form of a marker line are watched");
    for (group, pid) in [
        ("", "12"),
        ("7", ""),
        ("x", "12"),
        ("7", "0"),
        ("0", "12"),
        ("-7", "12"),
        ("+7", "12"),
        (" 7", "12"),
        ("7", "12 13"),
        ("7", "99999999999"),
    ] {
        let reason = refused(group, pid);
        assert!(
            reason.ends_with("is no process id"),
            "{group:?} {pid:?}: {reason}"
        );
    }
    let reason = refused("12", "7");
    assert!(reason.contains("7/stat"), "the ids swapped: {reason}");
    let reason = refused("8", "12");
    assert!(
        reason.starts_with("12 is no running member of the group 8"),
        "{reason}"
    );
    let present = |state: &str, threads| {
        Err(Stays::Runs {
            state: state.to_owned(),
            group: 7,
            threads,
        })
    };
    for (state, threads, expected) in [
        ("R", 1, present("R", 1)),
        ("Z", 2, present("Z", 2)),
        ("Z", 1, Ok(())),
        ("X", 1, Ok(())),
    ] {
        shows(state, 7, threads);
        let reason = refused("7", "12");
        assert_eq!(
            reason.is_empty(),
            expected.is_err(),
            "a watch on {state} with {threads} threads: {reason}"
        );
        assert_eq!(member.left(), expected, "{state} with {threads} threads");
    }
    shows("S", 7, 1);
    view("NStgid:\t7\t40\n");
    let reason = refused("7", "12");
    assert!(reason.contains("PID namespace"), "{reason}");
}

/// The check reports a worker that outlives a signal to its group and passes one that SIGKILL ended: a
/// worker that ignores SIGTERM still runs 200 ms after SIGTERM reached its group, and has exited once
/// SIGKILL has. The watch refuses the two ids swapped, and an exit seen once the watch has reached the
/// lifetime given is late. The group is ended and the leader reaped before any assertion.
#[test]
fn a_worker_that_outlives_a_signal_is_reported_and_one_sigkill_ended_is_gone() {
    let scratch = crate::paths::tests::Scratch::new("outlives");
    let (mut child, worker) = worker_group(&scratch.0, true);
    let group = pid_of(&child);
    let swapped = Member::watch_under(
        Path::new("/proc"),
        std::process::id(),
        &worker.pid.to_string(),
        &group.to_string(),
    );
    // SAFETY: `killpg` takes two integers and touches no memory of the caller; the leader is this
    // process's child, unreaped, so its id names its group.
    let signalled = unsafe { libc::killpg(group, libc::SIGTERM) };
    let stays = worker.gone(Duration::from_millis(200), LIFETIME);
    // SAFETY: as above.
    let killed = unsafe { libc::killpg(group, libc::SIGKILL) };
    let reaped = child.wait();
    let gone = worker.gone(GONE, LIFETIME);
    let late = worker.gone(GONE, Duration::ZERO);
    assert_eq!((signalled, killed), (0, 0));
    reaped.expect("the leader is reaped");
    assert!(
        swapped
            .as_ref()
            .is_err_and(|refused| refused.contains("is no running member")),
        "the watch of the leader as a member of the worker's id: {:?}",
        swapped.err()
    );
    assert!(
        matches!(&stays, Err(Stays::Runs { group: named, .. }) if *named == i64::from(group)),
        "the worker of the group {group} after SIGTERM: {stays:?}"
    );
    assert_eq!(
        gone,
        Ok(()),
        "the worker of the group {group} after SIGKILL"
    );
    assert!(matches!(late, Err(Stays::Late(_))), "{late:?}");
}

/// The variable that carries a case's token, the path of its marker, to each process its stand-in
/// starts.
const CASE: &str = "KESTRIKE_TOOLS_CASE";

fn shell(script: &str, marker: &Path) -> Kept {
    use std::process::Stdio;
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", script, "sh"])
        .arg(marker)
        .env(CASE, marker)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    Kept::start(&mut command)
}

struct Kept(Option<std::process::Child>);

impl Kept {
    /// `start` starts `command` for a case that reads the child's exit and signals it by its id.
    ///
    /// # Panics
    ///
    /// The test process ignores SIGCHLD or carries `SA_NOCLDWAIT`, before the start: the kernel would
    /// reap the child, and its id could then name another process.
    fn start(command: &mut Command) -> Self {
        sole_waiter();
        Self(Some(command.spawn().expect("the child starts")))
    }

    fn child(&mut self) -> &mut std::process::Child {
        self.0.as_mut().expect("the child is held")
    }

    fn released(mut self) -> std::process::Child {
        self.0.take().expect("the child is held")
    }
}

/// The drop signals a child that its own poll shows running and unreaped. A handle whose poll fails
/// or shows an exit gets no signal, since its id may name another process.
impl Drop for Kept {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take()
            && matches!(child.try_wait(), Ok(None))
        {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

const KEPT_ROLE: &str = "KESTRIKE_PROCESS_KEPT_ROLE";

/// The role starts a `Kept` child whose fork makes a marker, so the marker stands at the spawn's
/// return for a child that started. In a process whose SIGCHLD the case set to ignored, the fixture
/// refuses ahead of its spawn: the role fails with the refusal and no marker stands, so no child
/// started and the guard's drop had none to signal. In a process whose SIGCHLD the case set to its
/// default, the same role starts its child and passes. The case's own process must be able to wait
/// for its roles and refuses to start one otherwise.
#[test]
fn a_kept_fixture_refuses_an_ignored_sigchld_ahead_of_its_spawn() {
    use std::os::unix::process::CommandExt;
    let name = "a_kept_fixture_refuses_an_ignored_sigchld_ahead_of_its_spawn";
    if let Some(place) = started_again(KEPT_ROLE) {
        let marker = place.join("marker").into_os_string().into_encoded_bytes();
        let marker = std::ffi::CString::new(marker).expect("a path holds no NUL");
        let mut command = Command::new("/bin/true");
        let null = std::process::Stdio::null;
        command.stdin(null()).stdout(null()).stderr(null());
        // SAFETY: the hook runs in the forked child before `exec` and calls only `open` and `close`,
        // which are async-signal-safe, on a path built before the fork.
        unsafe {
            command.pre_exec(move || {
                let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_CLOEXEC;
                let made = libc::open(marker.as_ptr(), flags, 0o600);
                if made == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                libc::close(made);
                Ok(())
            });
        }
        drop(Kept::start(&mut command));
        return;
    }
    let id = module_path!()
        .split_once("::")
        .expect("a module of the crate");
    let id = format!("{}::{name}", id.1);
    for action in [libc::SIG_IGN, libc::SIG_DFL] {
        let mut role = Command::new(std::env::current_exe().expect("the test executable"));
        role.args([id.as_str(), "--exact", "--nocapture", "--test-threads=1"]);
        let start = Start::of(&mut role, KEPT_ROLE);
        // SAFETY: the hook runs in the forked child before `exec` and calls only `signal`, which is
        // async-signal-safe and touches no memory of the parent.
        unsafe {
            role.pre_exec(move || {
                libc::signal(libc::SIGCHLD, action);
                Ok(())
            });
        }
        let output = crate::restart::bounded(role, Duration::from_secs(120));
        start.expect_taken();
        let shown = String::from_utf8_lossy(&output.stderr);
        let started = start.place().join("marker").exists();
        if action == libc::SIG_IGN {
            let refusal = format!("{UNSTARTED}: {}", super::SIGCHLD_IGNORED);
            assert_eq!(output.status.code(), Some(101), "{shown}");
            assert!(shown.contains(&refusal), "{shown}");
            assert!(!started, "the fixture started a child: {shown}");
        } else {
            assert!(output.status.success() && started, "{shown}");
        }
    }
}

#[test]
fn the_kept_role_runs_only_with_the_token_of_its_start() {
    let name = "a_kept_fixture_refuses_an_ignored_sigchld_ahead_of_its_spawn";
    runs_its_own_rows(module_path!(), name, KEPT_ROLE, &[], 2);
}

fn published(marker: &Path) {
    let begun = Instant::now();
    while !marker.exists() {
        assert!(begun.elapsed() < WAIT, "the child publishes its marker");
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn watched(
    child: &mut std::process::Child,
    interrupt: &Interrupt,
    turned: &std::sync::atomic::AtomicBool,
) -> Result<std::io::Result<Option<std::process::Output>>, Interrupted> {
    let readers = super::Readers::of(child, usize::MAX).expect("the readers start");
    let reads = std::cell::Cell::new(0);
    let now = || {
        reads.set(reads.get() + 1);
        if reads.get() >= 2 {
            turned.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        Instant::now()
    };
    let mut poll = |child: &mut std::process::Child| child.try_wait();
    let turned = super::turns(
        child,
        readers,
        Instant::now().checked_add(WAIT),
        interrupt,
        &mut poll,
        &now,
        &std::thread::sleep,
    )?;
    Ok(turned.map(|ended| ended.map(|(output, _)| output)))
}

fn signalled(
    interrupt: &Interrupt,
    signal: i32,
    turned: &std::sync::atomic::AtomicBool,
    ready: impl Fn() -> bool,
) -> Instant {
    let begun = Instant::now();
    while !(turned.load(std::sync::atomic::Ordering::SeqCst) && ready()) {
        assert!(
            begun.elapsed() < WAIT,
            "the capture starts a second turn with no signal recorded"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    let recorded = Instant::now();
    interrupt.record(signal);
    recorded
}

/// The shell function `name` prints the stat record of the process `$1` as one line, and `m` is the
/// marker's path.
const NAME: &str = "name() { read -r s < \"/proc/$1/stat\"; printf '%s\\n' \"$s\"; }\nm=$1\n";

/// `descendants` pins each process in `named`. Each must carry the case's token, which `shell` gives
/// the child and the child's descendants inherit.
fn descendants(marker: &Path, named: &[Stat]) -> Vec<Pinned> {
    let pinned = |stat: &Stat| {
        Pinned::carrying(stat.pid, CASE, marker.as_os_str())
            .unwrap_or_else(|error| panic!("the descendant {} is pinned: {error}", stat.pid))
    };
    named.iter().map(pinned).collect()
}

/// `guarded` pins the held child and the descendants its marker names behind the child's own record,
/// the marker's first.
fn guarded(held: &mut Kept, marker: &Path) -> (Pinned, Vec<Pinned>) {
    let child = Pinned::child(held.child());
    let named = records(marker).expect("the marker holds stat records");
    let (first, rest) = named.split_first().expect("the marker names the child");
    assert_eq!(
        first.pid, child.pid,
        "the marker's first record is the child's"
    );
    (child, descendants(marker, rest))
}

/// `alone` pins the held child of a case whose marker names the child and no other process. It
/// checks the marker ahead of the pin and pins no process a further record names.
fn alone(held: &mut Kept, marker: &Path) -> Pinned {
    let named = records(marker).expect("the marker holds stat records");
    let pids: Vec<_> = named.iter().map(|stat| stat.pid).collect();
    let child = pid_of(held.child());
    assert_eq!(pids, [child], "the marker names the child alone");
    Pinned::child(held.child())
}

#[test]
fn a_bounded_capture_returns_the_output_of_an_exit_within_its_limit() {
    let scratch = crate::paths::tests::Scratch::new("bounded-exit");
    let child = shell(
        "printf out; printf err >&2; exit 3",
        &scratch.0.join("marker"),
    );
    let output =
        super::captured_within(child.released(), Duration::from_secs(30), &Interrupt::new())
            .expect("no signal")
            .expect("the capture reads")
            .expect("the child exits within the limit");
    assert_eq!(
        (
            output.status.code(),
            output.stdout.as_slice(),
            output.stderr.as_slice()
        ),
        (Some(3), &b"out"[..], &b"err"[..])
    );
}

/// The stand-in writes `refused` and a line feed on its standard error and 20,000 lines of eight
/// bytes on its standard output, `0000000` to `0019999` with a line feed each: 160,000 bytes, more
/// than a pipe holds. Then it exits 3. A capture that names no bound returns every byte of both
/// streams. A capture that keeps 1,003 bytes of a stream returns the first 1,003 bytes the stand-in
/// wrote on its standard output, the lines `0000000` to `0000124` and `000` of the next, in a buffer
/// that holds no more, and its standard error whole. A reader that stops reading at its bound leaves
/// the stand-in at a full pipe, and the capture then returns no output at its limit. A capture that
/// keeps every byte and cuts the stream at its return gives the same bytes in a buffer of the
/// stream's size.
#[test]
fn a_capture_that_keeps_a_bound_returns_each_stream_s_first_bytes_and_reads_the_rest_to_its_end() {
    const KEEP: usize = 1003;
    let scratch = crate::paths::tests::Scratch::new("kept-prefix");
    let script = "printf 'refused\\n' >&2; i=0; \
                  while [ $i -lt 20000 ]; do printf '%07d\\n' $i; i=$((i+1)); done; exit 3";
    let marker = scratch.0.join("marker");
    let limit = Duration::from_secs(60);
    let whole = super::captured_within(shell(script, &marker).released(), limit, &Interrupt::new())
        .expect("no signal")
        .expect("the capture reads")
        .expect("the child exits within the limit");
    let lines = |count: usize| -> String { (0..count).map(|at| format!("{at:07}\n")).collect() };
    assert_eq!(
        (whole.status.code(), whole.stderr.as_slice()),
        (Some(3), &b"refused\n"[..])
    );
    assert!(
        whole.stdout == lines(20_000).into_bytes(),
        "a capture with no bound returned {} bytes of the 160,000",
        whole.stdout.len()
    );
    let kept = shell(script, &marker).released();
    let (output, _) = super::kept_within(kept, limit, KEEP, &Interrupt::new())
        .expect("no signal")
        .expect("the capture reads")
        .expect("the child exits within the limit");
    let first = lines(125) + "000";
    assert_eq!(first.len(), KEEP, "premise: 125 lines and three bytes");
    assert_eq!(
        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).as_ref(),
            output.stderr.as_slice()
        ),
        (Some(3), first.as_str(), &b"refused\n"[..])
    );
    assert!(
        output.stdout.capacity() <= KEEP,
        "the reader held a buffer of {} bytes for a bound of {KEEP}",
        output.stdout.capacity()
    );
}

/// The time beside a kept output is the capture's latest sight of the child's end. The first
/// stand-in closes both streams at once and exits 300 ms later. The second exits at once and leaves
/// a process that holds both streams open for 300 ms. For each, the time lies 300 ms or more behind
/// a reading ahead of the stand-in's start and no later than a reading behind the capture's return.
/// A capture whose time is the later of its readers' samples alone fails the first stand-in, and
/// one whose time is the reading behind its reap alone fails the second.
#[test]
fn the_time_of_a_kept_capture_follows_the_exit_and_the_end_of_both_streams() {
    let held = Duration::from_millis(300);
    for script in [
        "exec >&- 2>&-; /bin/sleep 0.3; exit 3",
        "/bin/sleep 0.3 & exit 3",
    ] {
        let scratch = crate::paths::tests::Scratch::new("kept-end");
        let begun = Instant::now();
        let child = shell(script, &scratch.0.join("marker")).released();
        let (output, ended) =
            super::kept_within(child, Duration::from_secs(60), 16, &Interrupt::new())
                .expect("no signal")
                .expect("the capture reads")
                .expect("the child exits within the limit");
        let returned = Instant::now();
        assert_eq!(output.status.code(), Some(3), "{script}");
        assert!(
            ended.duration_since(begun) >= held && ended <= returned,
            "{script}: the end was seen {:?} behind the start, and the capture returned {:?} behind it",
            ended.duration_since(begun),
            returned.duration_since(begun)
        );
    }
}

/// A stream that gives `left` more bytes, the values 0 to 250 in turn.
struct Patterned {
    left: usize,
    next: u8,
}

impl std::io::Read for Patterned {
    fn read(&mut self, chunk: &mut [u8]) -> std::io::Result<usize> {
        let count = chunk.len().min(self.left);
        for byte in &mut chunk[..count] {
            *byte = self.next;
            self.next = (self.next + 1) % 251;
        }
        self.left -= count;
        Ok(count)
    }
}

/// A reader that keeps 10,000 bytes reads a stream of 16 MiB to its end, returns the stream's first
/// 10,000 bytes and asks the allocator for fewer than 20,000 bytes in all, on the thread that runs
/// it: its buffer doubles up to the bound and no further. A reader that keeps every byte until the
/// stream ends asks for the stream's 16 MiB and more, whatever it cuts behind the end. With no
/// bound the reader returns every byte.
#[test]
fn a_reader_asks_the_allocator_for_less_than_twice_its_bound_whatever_the_stream_holds() {
    const KEEP: usize = 10_000;
    const WRITTEN: usize = 16 << 20;
    let abandoned = std::sync::atomic::AtomicBool::new(false);
    let pattern = |count: usize| -> Vec<u8> { (0..=250).cycle().take(count).collect() };
    let mut stream = Patterned {
        left: WRITTEN,
        next: 0,
    };
    let (drained, asked) = crate::heap::asked(|| super::drained(&mut stream, &abandoned, KEEP));
    let (bytes, ended) = drained.expect("the stream reads");
    assert_eq!(stream.left, 0, "the reader reads the stream to its end");
    assert!(ended.is_some(), "the reader samples the clock at the end");
    assert!(
        bytes == pattern(KEEP),
        "the reader kept {} bytes that are not the stream's first {KEEP}",
        bytes.len()
    );
    assert!(
        asked < 2 * KEEP,
        "the reader asked the allocator for {asked} bytes"
    );
    let mut stream = Patterned {
        left: WRITTEN,
        next: 0,
    };
    let (bytes, _) = super::drained(&mut stream, &abandoned, usize::MAX).expect("the stream reads");
    assert!(
        bytes == pattern(WRITTEN),
        "a reader with no bound returned {} bytes of the stream's {WRITTEN}",
        bytes.len()
    );
}

#[test]
fn a_bounded_capture_kills_and_reaps_a_running_child_at_its_limit_and_leaves_a_descendant() {
    for running in [true, false] {
        let scratch = crate::paths::tests::Scratch::new("bounded-limit");
        let marker = scratch.0.join("marker");
        let tail = if running {
            "exec /bin/sleep 600"
        } else {
            "exit 0"
        };
        let script = format!(
            "{NAME}/bin/sleep 30 & d=$!; {{ name $$; name $d; }} > \"$m.tmp\" && /bin/mv \"$m.tmp\" \"$m\"; {tail}"
        );
        let limit = Duration::from_millis(2500);
        let mut held = shell(&script, &marker);
        published(&marker);
        let (child, descendants) = guarded(&mut held, &marker);
        let begun = Instant::now();
        let captured = super::captured_from(held.child(), limit, &Interrupt::new());
        let elapsed = begun.elapsed();
        assert!(matches!(captured, Ok(Ok(None))), "{captured:?}");
        assert!(
            elapsed >= limit && elapsed < Duration::from_secs(10),
            "{elapsed:?}"
        );
        let [descendant] = descendants.as_slice() else {
            panic!("{descendants:?}");
        };
        assert!(
            child.reaped(),
            "the child {child:?} is reaped before the return"
        );
        assert!(
            !descendant.ended(),
            "the descendant {descendant:?} that holds the pipes runs on"
        );
    }
}

#[test]
fn a_signal_recorded_during_a_bounded_capture_kills_and_reaps_the_child() {
    for running in [true, false] {
        let interrupt = Interrupt::new();
        let turned = std::sync::atomic::AtomicBool::new(false);
        let scratch = crate::paths::tests::Scratch::new("bounded-signal");
        let marker = scratch.0.join("marker");
        let script = if running {
            format!("{NAME}name $$ > \"$m.tmp\" && /bin/mv \"$m.tmp\" \"$m\"; exec /bin/sleep 600")
        } else {
            format!(
                "{NAME}/bin/sleep 30 & d=$!; {{ name $$; name $d; }} > \"$m.tmp\" && /bin/mv \"$m.tmp\" \"$m\"; exit 0"
            )
        };
        let mut held = shell(&script, &marker);
        published(&marker);
        let (child, descendants) = guarded(&mut held, &marker);
        let (stop, elapsed) = std::thread::scope(|scope| {
            let signaller = scope.spawn(|| {
                signalled(&interrupt, libc::SIGHUP, &turned, || {
                    running || child.reaped()
                })
            });
            let stop = watched(held.child(), &interrupt, &turned);
            let returned = Instant::now();
            let recorded = signaller.join().expect("the signalling thread ends");
            (stop, returned.saturating_duration_since(recorded))
        });
        assert_eq!(stop.map(|_| ()), Err(Interrupted(libc::SIGHUP)));
        assert!(
            elapsed < Duration::from_secs(5),
            "returned {elapsed:?} after the signal"
        );
        assert!(
            child.reaped(),
            "the capture reaped the child {child:?} before the case's guard ends it"
        );
        assert_eq!(descendants.len(), usize::from(!running));
        for descendant in &descendants {
            assert!(!descendant.ended(), "the descendant {descendant:?} runs on");
        }
        drop(held);
    }
}

/// A marker with a second record fails the one-child fixture, and the process that record names
/// runs on: the fixture pins the child alone, so its failure signals no other process.
#[test]
fn a_one_child_fixture_refuses_a_marker_with_a_further_record_and_leaves_its_process_running() {
    let scratch = crate::paths::tests::Scratch::new("bounded-alone");
    let marker = scratch.0.join("marker");
    let script = format!(
        "{NAME}/bin/sleep 30 & d=$!; {{ name $$; name $d; }} > \"$m.tmp\" && /bin/mv \"$m.tmp\" \"$m\"; exec /bin/sleep 600"
    );
    let mut held = shell(&script, &marker);
    published(&marker);
    let refused =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| alone(&mut held, &marker)));
    let message = refused.expect_err("a second record fails the fixture");
    let message = message.downcast_ref::<String>().expect("a formatted panic");
    assert!(
        message.contains("the marker names the child alone"),
        "{message}"
    );
    let (child, further) = guarded(&mut held, &marker);
    let [further] = further.as_slice() else {
        panic!("{further:?}");
    };
    assert!(!child.ended(), "the child {child:?} runs on");
    assert!(!further.ended(), "the further process {further:?} runs on");
    drop(held);
}

/// When the record takes its signal, for a capture whose readers did not start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arrives {
    Never,
    AheadOfTheCapture,
    /// Behind the kill and the wait of the child, inside the capture's cleanup.
    InTheCleanup,
}

#[test]
fn a_capture_whose_readers_did_not_start_reaps_the_child_and_then_reads_the_record() {
    for arrives in [
        Arrives::Never,
        Arrives::AheadOfTheCapture,
        Arrives::InTheCleanup,
    ] {
        let scratch = crate::paths::tests::Scratch::new("bounded-unread");
        let marker = scratch.0.join("marker");
        let script =
            format!("{NAME}name $$ > \"$m.tmp\" && /bin/mv \"$m.tmp\" \"$m\"; exec /bin/sleep 600");
        let mut held = shell(&script, &marker);
        published(&marker);
        let child = alone(&mut held, &marker);
        let interrupt = Interrupt::new();
        if arrives == Arrives::AheadOfTheCapture {
            interrupt.record(libc::SIGTERM);
        }
        let mut end = |child: &mut std::process::Child| {
            let ended = super::killed(child);
            if arrives == Arrives::InTheCleanup {
                interrupt.record(libc::SIGTERM);
            }
            ended
        };
        let start = std::io::Error::from_raw_os_error(libc::EAGAIN);
        let ended = super::unread(held.child(), start, &interrupt, &mut end);
        assert!(
            child.reaped(),
            "{arrives:?}: the child {child:?} is reaped before the return"
        );
        match (arrives, ended) {
            (Arrives::Never, Ok(Err(error))) => {
                assert_eq!(error.raw_os_error(), Some(libc::EAGAIN));
            }
            (Arrives::AheadOfTheCapture | Arrives::InTheCleanup, Err(stop)) => {
                assert_eq!(stop, Interrupted(libc::SIGTERM), "{arrives:?}");
            }
            (arrives, ended) => panic!("{arrives:?}: {ended:?}"),
        }
        drop(held);
    }
}

/// A cleanup that fails returns its own error ahead of a recorded signal and of the start's error.
#[test]
fn a_capture_whose_readers_did_not_start_returns_a_failed_cleanup_s_error_over_a_recorded_signal() {
    for signal in [None, Some(libc::SIGTERM)] {
        let scratch = crate::paths::tests::Scratch::new("bounded-unread-cleanup");
        let marker = scratch.0.join("marker");
        let script =
            format!("{NAME}name $$ > \"$m.tmp\" && /bin/mv \"$m.tmp\" \"$m\"; exec /bin/sleep 600");
        let mut held = shell(&script, &marker);
        published(&marker);
        let child = alone(&mut held, &marker);
        let interrupt = Interrupt::new();
        if let Some(signal) = signal {
            interrupt.record(signal);
        }
        let mut end =
            |_: &mut std::process::Child| Err(std::io::Error::from_raw_os_error(libc::EPERM));
        let start = std::io::Error::from_raw_os_error(libc::EAGAIN);
        let ended = super::unread(held.child(), start, &interrupt, &mut end);
        match ended {
            Ok(Err(error)) => assert_eq!(error.raw_os_error(), Some(libc::EPERM), "{signal:?}"),
            ended => panic!("{signal:?}: {ended:?}"),
        }
        assert!(
            !child.ended(),
            "{signal:?}: the failed cleanup ended nothing"
        );
        drop(held);
    }
}

const UNSTARTED_ROLE: &str = "KESTRIKE_PROCESS_UNSTARTED_ROLE";
/// The variable that names, to the role, the file it creates where the process limit did not bind.
const UNSTARTED_NOTE: &str = "KESTRIKE_PROCESS_UNSTARTED_NOTE";

/// `process_limited` sets the soft `RLIMIT_NPROC` to zero for `body` and restores the saved limit
/// when `body` returns normally.
fn process_limited<T>(body: impl FnOnce() -> T) -> T {
    let mut found = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` writes one `rlimit` through the pointer, which refers to a live local.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_NPROC, &raw mut found) };
    assert_eq!(read, 0, "{}", std::io::Error::last_os_error());
    let set = |limit: libc::rlimit| {
        // SAFETY: `setrlimit` reads one `rlimit` through the pointer, which refers to a live local.
        let set = unsafe { libc::setrlimit(libc::RLIMIT_NPROC, &raw const limit) };
        assert_eq!(set, 0, "{}", std::io::Error::last_os_error());
    };
    set(libc::rlimit {
        rlim_cur: 0,
        ..found
    });
    let result = body();
    set(found);
    result
}

/// The test reruns in a separate process to isolate the change to `RLIMIT_NPROC`.
/// When the limit binds, the capture's first reader thread fails to start with `EAGAIN` while the
/// child runs.
/// The capture reaps the child before returning. A recorded signal takes precedence over `EAGAIN`
/// as the outer `Err(Interrupted(signal))`.
/// The kernel enforces the limit on unprivileged users only. If a thread starts under the limit,
/// the readers start too: the capture then ends at its limit or by the recorded signal, with the
/// child reaped, and the test prints a `skipped:` line that names the unbound limit.
#[test]
fn a_reader_thread_refused_by_the_process_limit_ends_the_capture_by_the_record() {
    let name = "a_reader_thread_refused_by_the_process_limit_ends_the_capture_by_the_record";
    if started_again(UNSTARTED_ROLE).is_none() {
        let noted = crate::paths::tests::Scratch::new("bounded-unstarted-note");
        let unbound = noted.0.join("unbound");
        let mut launcher = Command::new(std::env::current_exe().expect("the test executable"));
        launcher.env(UNSTARTED_NOTE, &unbound);
        crate::restart::rerun(launcher, module_path!(), name, UNSTARTED_ROLE);
        if unbound.exists() {
            eprintln!(
                "skipped: this process starts a thread under a process limit of zero, so no reader start failed"
            );
        }
        return;
    }
    let limit = Duration::from_millis(500);
    let mut unbound = false;
    for signal in [None, Some(libc::SIGTERM)] {
        let scratch = crate::paths::tests::Scratch::new("bounded-unstarted");
        let marker = scratch.0.join("marker");
        let script =
            format!("{NAME}name $$ > \"$m.tmp\" && /bin/mv \"$m.tmp\" \"$m\"; exec /bin/sleep 600");
        let mut held = shell(&script, &marker);
        published(&marker);
        let child = alone(&mut held, &marker);
        let interrupt = Interrupt::new();
        if let Some(signal) = signal {
            interrupt.record(signal);
        }
        let (bound, captured) = process_limited(|| {
            let bound = match std::thread::Builder::new().spawn(|| ()) {
                Ok(started) => {
                    started.join().expect("the probe thread ends");
                    false
                }
                Err(_) => true,
            };
            (bound, super::captured_from(held.child(), limit, &interrupt))
        });
        unbound |= !bound;
        assert!(
            child.reaped(),
            "{signal:?}: the child {child:?} is reaped before the return"
        );
        match (bound, signal, captured) {
            (true, None, Ok(Err(error))) => assert_eq!(error.raw_os_error(), Some(libc::EAGAIN)),
            (false, None, Ok(Ok(None))) => {}
            (_, Some(signal), Err(stop)) => assert_eq!(stop, Interrupted(signal)),
            (bound, signal, captured) => panic!("bound {bound}, {signal:?}: {captured:?}"),
        }
        drop(held);
    }
    if unbound {
        let note = std::env::var_os(UNSTARTED_NOTE).expect("the starter names the note");
        std::fs::File::create_new(note).expect("the note is new");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown {
    Finished,
    Running,
    ExitsInPause,
    /// The poll reaps the child once the capture has taken both slots' results, and reads it as
    /// running before that.
    ExitsOnceLooked,
    /// The poll fails while the child waits for its input.
    Unpolled,
    /// The poll fails once the child has exited and stands unreaped.
    UnpolledExited,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stream {
    Ended(Option<Instant>),
    EndsInPoll(Instant),
    /// The row stores the stream's result during clock reading `n`, where the first field gives `n`
    /// and counting starts at 1.
    EndsAtReading(usize, Instant),
    /// The row stores a read error during the first poll.
    FailsInPoll,
    /// The row drops the reader's handle during the first poll with the slot empty.
    LeavesInPoll,
    Open,
    /// The reader's handle is gone and its slot is empty.
    Unstored,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Clock<'a> {
    Reads(&'a [Instant]),
    /// The capture has no deadline, as where its limit overflows the clock.
    Unbounded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Signal {
    Clear,
    Recorded,
    InPoll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Turned {
    Output,
    Limit,
    Stopped,
    Failed,
    Lost,
    Unread,
}

type TurnRow<'a> = (Shown, Stream, Stream, Clock<'a>, Signal, Turned, usize);

/// When a row stores a stream's result: during the first poll, or during a clock reading.
#[derive(Clone, Copy, PartialEq, Eq)]
enum When {
    Poll,
    Reading(usize),
}

/// What a row puts into a slot when the stream's time comes, before it drops the slot's handle.
enum Stored {
    Result(super::Drained),
    ReadError,
    Nothing,
}

type Pending = Vec<(When, super::Slot, Stored)>;

/// `reader` returns the slot a row hands the capture for `stream`. A stream that ends later adds its
/// result to `pending`, which holds the slot's second handle as a reader thread would.
fn reader(stream: Stream, bytes: &'static [u8], pending: &mut Pending) -> super::Slot {
    let slot = super::Slot::default();
    let mut later = |when, stored| pending.push((when, std::sync::Arc::clone(&slot), stored));
    let result = |ended| Stored::Result((bytes.to_vec(), Some(ended)));
    match stream {
        Stream::Ended(ended) => {
            let bytes = ended.map_or(Vec::new(), |_| bytes.to_vec());
            *slot.lock().expect("the slot locks") = Some(Ok((bytes, ended)));
        }
        Stream::EndsInPoll(ended) => later(When::Poll, result(ended)),
        Stream::EndsAtReading(reading, ended) => later(When::Reading(reading), result(ended)),
        Stream::FailsInPoll => later(When::Poll, Stored::ReadError),
        Stream::LeavesInPoll => later(When::Poll, Stored::Nothing),
        Stream::Open => later(When::Reading(usize::MAX), Stored::Nothing),
        Stream::Unstored => {}
    }
    slot
}

fn stored(pending: &std::cell::RefCell<Pending>, when: When) {
    pending.borrow_mut().retain(|(due, slot, stored)| {
        if *due == when {
            let result = match stored {
                Stored::Result(result) => Some(Ok(result.clone())),
                Stored::ReadError => Some(Err(std::io::Error::other("the read fails"))),
                Stored::Nothing => None,
            };
            *slot.lock().expect("the slot locks") = result;
        }
        *due != when
    });
}

/// `ended` returns once the child `pid`, which the caller holds unreaped, has exited.
fn ended(pid: libc::pid_t) {
    let begun = Instant::now();
    while waitable(pid, false) != Some(true) {
        assert!(begun.elapsed() < WAIT, "the child {pid} exits");
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Each row is one capture: what the child shows a poll, each stream's state, the clock's readings, the
/// signal, then what the capture returns and its count of polls. A clock read past a row's list reads
/// behind the deadline.
#[test]
fn a_turn_of_a_bounded_capture_decides_by_the_signal_the_streams_ends_the_exit_and_the_clock() {
    use Clock::{Reads, Unbounded};
    use Shown::{ExitsInPause, ExitsOnceLooked, Finished, Running, Unpolled, UnpolledExited};
    use Signal::{Clear, InPoll, Recorded};
    use Stream::{Ended, EndsAtReading, EndsInPoll, FailsInPoll, LeavesInPoll, Open, Unstored};
    use Turned::{Failed, Limit, Lost, Output, Stopped, Unread};
    let cutoff = Instant::now() + Duration::from_secs(3600);
    let inside = cutoff - Duration::from_secs(1);
    let behind = cutoff + Duration::from_nanos(1);
    let (timely, late, absent) = (Ended(Some(inside)), Ended(Some(behind)), Ended(None));
    let (on_time, in_poll, tardy) = (Ended(Some(cutoff)), EndsInPoll(inside), EndsInPoll(behind));
    let (at_first, at_third) = (EndsAtReading(1, inside), EndsAtReading(3, inside));
    let (fails, leaves) = (FailsInPoll, LeavesInPoll);
    let lists = ([inside], [cutoff], [behind]);
    let (early, edge, past) = (Reads(&lists.0), Reads(&lists.1), Reads(&lists.2));
    let lists = (
        [inside, inside, behind],
        [inside, inside, cutoff],
        [inside, behind, behind],
    );
    let (in_in_out, in_in_edge, in_out_out) = (Reads(&lists.0), Reads(&lists.1), Reads(&lists.2));
    let rows: [TurnRow<'_>; 49] = [
        (Finished, timely, timely, early, Clear, Output, 1),
        (Finished, timely, timely, edge, Clear, Output, 1),
        (Finished, timely, timely, past, Clear, Output, 1),
        (Finished, on_time, on_time, past, Clear, Output, 1),
        (Finished, on_time, timely, past, Clear, Output, 1),
        (Finished, absent, absent, past, Clear, Output, 1),
        (Finished, absent, timely, past, Clear, Output, 1),
        (Finished, late, timely, past, Clear, Limit, 1),
        (Finished, timely, late, past, Clear, Limit, 1),
        (Finished, absent, late, past, Clear, Limit, 1),
        (Finished, late, absent, past, Clear, Limit, 1),
        (Finished, timely, timely, early, Recorded, Stopped, 1),
        (Finished, timely, timely, past, Recorded, Stopped, 1),
        (Finished, timely, timely, early, InPoll, Stopped, 1),
        (Finished, in_poll, in_poll, early, Clear, Output, 1),
        (Running, timely, timely, edge, Clear, Limit, 1),
        (Running, timely, timely, in_in_out, Clear, Limit, 2),
        (Running, timely, timely, early, Recorded, Stopped, 1),
        (Running, timely, timely, past, Recorded, Stopped, 1),
        (Finished, Open, Open, edge, Clear, Limit, 1),
        (Finished, Open, timely, edge, Clear, Limit, 1),
        (Finished, timely, Open, edge, Clear, Limit, 1),
        (Finished, Open, Open, in_in_edge, Clear, Limit, 1),
        (Finished, Open, Open, early, Recorded, Stopped, 1),
        (Finished, Open, timely, early, Recorded, Stopped, 1),
        (Unpolled, timely, timely, early, Clear, Failed, 1),
        (Unpolled, timely, timely, past, Recorded, Failed, 1),
        (ExitsInPause, timely, timely, in_out_out, Clear, Limit, 2),
        (Finished, Unstored, timely, early, Clear, Lost, 1),
        (Finished, in_poll, in_poll, edge, Clear, Output, 1),
        (Finished, in_poll, in_poll, past, Clear, Output, 1),
        (Finished, timely, at_third, in_in_out, Clear, Output, 1),
        (Finished, at_third, timely, in_in_out, Clear, Output, 1),
        (Finished, at_first, at_first, edge, Clear, Output, 1),
        (Finished, late, late, Unbounded, Clear, Output, 1),
        (ExitsInPause, timely, timely, Unbounded, Clear, Output, 2),
        (UnpolledExited, timely, timely, early, Clear, Failed, 1),
        (Finished, timely, Unstored, early, Clear, Lost, 1),
        (Finished, fails, timely, edge, Clear, Unread, 1),
        (Finished, timely, fails, edge, Clear, Unread, 1),
        (Finished, fails, timely, past, Clear, Unread, 1),
        (Finished, timely, fails, past, Clear, Unread, 1),
        (Finished, leaves, timely, edge, Clear, Lost, 1),
        (Finished, timely, leaves, edge, Clear, Lost, 1),
        (Finished, tardy, timely, edge, Clear, Limit, 1),
        (Finished, timely, tardy, edge, Clear, Limit, 1),
        (Finished, fails, late, edge, Clear, Unread, 1),
        (Finished, late, fails, edge, Clear, Unread, 1),
        (ExitsOnceLooked, timely, timely, edge, Clear, Output, 1),
    ];
    let mut failures = Vec::new();
    for (at, row) in rows.into_iter().enumerate() {
        let label = format!("row {at} {row:?}");
        failures.extend(
            turned(row, cutoff)
                .into_iter()
                .map(|what| format!("{label}: {what}")),
        );
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// `turned` runs the capture of one row against the deadline `cutoff` and returns each check that
/// fails. The row's poll and clock store results when they come due. A child that waits for its
/// input gets SIGKILL through its pidfd if the capture has not returned within [`WAIT`], so a wait
/// behind a failed poll fails the row's check of the child's status.
fn turned(row: TurnRow<'_>, cutoff: Instant) -> Vec<String> {
    use Shown::{ExitsInPause, ExitsOnceLooked, Finished, Running, Unpolled, UnpolledExited};
    use std::process::Stdio;
    let (shown, out, err, clock, signal, expected, polled) = row;
    let behind = cutoff + Duration::from_nanos(1);
    let fed = matches!(shown, Unpolled | UnpolledExited);
    let program = match shown {
        Finished | ExitsInPause | ExitsOnceLooked => "exit 3",
        Running => "exec /bin/sleep 600",
        Unpolled | UnpolledExited => "read -r line; exit 7",
    };
    let mut child = Kept::start(
        Command::new("/bin/sh")
            .args(["-c", program])
            .stdin(if fed { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::null())
            .stderr(Stdio::null()),
    );
    let input = std::cell::RefCell::new(child.child().stdin.take());
    let pinned = Pinned::child(child.child());
    let abandoned = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut pending = Pending::new();
    let readers = super::Readers {
        out: reader(out, b"out", &mut pending),
        err: reader(err, b"err", &mut pending),
        abandoned: std::sync::Arc::clone(&abandoned),
    };
    let looked = (shown == ExitsOnceLooked).then(|| {
        [
            std::sync::Arc::clone(&readers.out),
            std::sync::Arc::clone(&readers.err),
        ]
    });
    let pending = std::cell::RefCell::new(pending);
    let interrupt = Interrupt::new();
    if signal == Signal::Recorded {
        interrupt.record(libc::SIGINT);
    }
    let (polls, pauses, reads) = (
        std::cell::Cell::new(0),
        std::cell::Cell::new(0),
        std::cell::Cell::new(0),
    );
    let sleep = |_: Duration| pauses.set(pauses.get() + 1);
    let mut poll = |child: &mut std::process::Child| {
        polls.set(polls.get() + 1);
        let taken = looked
            .iter()
            .flatten()
            .all(|slot| slot.lock().expect("the slot locks").is_none());
        let status = match shown {
            Finished => child.wait().map(Some),
            Running => child.try_wait(),
            ExitsInPause if pauses.get() == 0 => Ok(None),
            ExitsInPause => child.wait().map(Some),
            ExitsOnceLooked if taken => child.wait().map(Some),
            ExitsOnceLooked => Ok(None),
            Unpolled => Err(std::io::Error::other("the poll fails")),
            UnpolledExited => {
                drop(input.borrow_mut().take());
                ended(pinned.pid);
                Err(std::io::Error::other("the poll fails"))
            }
        };
        if polls.get() == 1 {
            stored(&pending, When::Poll);
        }
        if signal == Signal::InPoll {
            interrupt.record(libc::SIGINT);
        }
        status
    };
    let now = || {
        reads.set(reads.get() + 1);
        stored(&pending, When::Reading(reads.get()));
        match clock {
            Clock::Reads(listed) => listed.get(reads.get() - 1).copied().unwrap_or(behind),
            Clock::Unbounded => behind,
        }
    };
    let deadline = (clock != Clock::Unbounded).then_some(cutoff);
    let (returned, watch) = std::sync::mpsc::channel::<()>();
    let captured = std::thread::scope(|scope| {
        if fed {
            let pinned = &pinned;
            scope.spawn(move || {
                let timeout = std::sync::mpsc::RecvTimeoutError::Timeout;
                if watch.recv_timeout(WAIT) == Err(timeout) {
                    let _ = pinned.signal(libc::SIGKILL);
                }
            });
        }
        let captured = super::turns(
            child.child(),
            readers,
            deadline,
            &interrupt,
            &mut poll,
            &now,
            &sleep,
        );
        drop(returned);
        captured
    });
    let bytes = |stream: Stream, bytes: &'static [u8]| match stream {
        Stream::Ended(None)
        | Stream::FailsInPoll
        | Stream::LeavesInPoll
        | Stream::Open
        | Stream::Unstored => &b""[..],
        Stream::Ended(Some(_)) | Stream::EndsInPoll(_) | Stream::EndsAtReading(..) => bytes,
    };
    let got = match &captured {
        Ok(Ok(Some((output, _))))
            if (
                output.status.code(),
                output.stdout.as_slice(),
                output.stderr.as_slice(),
            ) == (Some(3), bytes(out, b"out"), bytes(err, b"err")) =>
        {
            Some(Turned::Output)
        }
        Ok(Ok(None)) => Some(Turned::Limit),
        Err(Interrupted(libc::SIGINT)) => Some(Turned::Stopped),
        Ok(Err(error)) if error.to_string() == "the poll fails" => Some(Turned::Failed),
        Ok(Err(error)) if error.to_string() == "the read fails" => Some(Turned::Unread),
        Ok(Err(error)) if error.to_string() == "a reader thread ended without a result" => {
            Some(Turned::Lost)
        }
        _ => None,
    };
    let mut failures = Vec::new();
    let mut check = |holds: bool, what: String| {
        if !holds {
            failures.push(what);
        }
    };
    check(
        got == Some(expected),
        format!("{captured:?} where {expected:?} is due"),
    );
    if let Ok(Ok(Some((_, ended)))) = &captured {
        // The time of the end is the later of the samples the row gave its two streams, and none
        // where it gave neither stream one. A turn that returns a reading of its own clock fails
        // the rows whose clock reads another instant than their streams ended at, and one that
        // returns one stream's sample alone fails the row whose streams end at two instants or
        // the row of which one stream has none.
        let sample = |stream: Stream| match stream {
            Stream::Ended(sample) => sample,
            Stream::EndsInPoll(sample) | Stream::EndsAtReading(_, sample) => Some(sample),
            Stream::FailsInPoll | Stream::LeavesInPoll | Stream::Open | Stream::Unstored => None,
        };
        let later = sample(out).max(sample(err));
        check(
            *ended == later,
            format!("the end's time {ended:?} where {later:?} is due"),
        );
    }
    check(
        polls.get() == polled,
        format!("{} polls of the child where {polled} are due", polls.get()),
    );
    let (readings, paused) = match clock {
        Clock::Reads(listed) => (
            listed.len(),
            listed
                .iter()
                .skip(1)
                .step_by(2)
                .filter(|read| **read < cutoff)
                .count(),
        ),
        Clock::Unbounded => (0, polled - 1),
    };
    check(
        reads.get() == readings,
        format!(
            "{} readings of the clock where {readings} are due",
            reads.get()
        ),
    );
    check(
        pauses.get() == paused,
        format!("{} pauses where {paused} are due", pauses.get()),
    );
    let returned_late = expected == Turned::Limit
        && out != Stream::Open
        && err != Stream::Open
        && shown == Finished;
    check(
        abandoned.load(std::sync::atomic::Ordering::SeqCst)
            == (!matches!(expected, Turned::Output | Turned::Lost | Turned::Unread)
                && !returned_late),
        "the flag that ends the readers".to_owned(),
    );
    match shown {
        Unpolled | UnpolledExited => {
            if shown == UnpolledExited {
                let unreaped = waitable(pinned.pid, false);
                check(
                    unreaped == Some(true),
                    format!(
                        "the exited child reads {unreaped:?} at the return, where a wait behind the failed poll reaps it"
                    ),
                );
            }
            drop(input.borrow_mut().take());
            let status = child.child().wait().expect("the child is reaped");
            check(
                status.code() == Some(7),
                format!(
                    "the child ends with {status:?} once its input closes, where a signal behind a failed poll ends it otherwise"
                ),
            );
        }
        Finished | ExitsInPause | ExitsOnceLooked | Running => {
            check(
                pinned.reaped(),
                format!("the child {} is not reaped at the return", pinned.pid),
            );
            let status = child.child().try_wait();
            check(
                shown != Running
                    || matches!(&status, Ok(Some(status)) if status.signal() == Some(libc::SIGKILL)),
                format!("the capture's wait read {status:?}, where SIGKILL ends a running child"),
            );
        }
    }
    failures
}

#[test]
fn a_turn_returns_while_a_reader_holds_its_slot_for_the_store() {
    use std::sync::mpsc::RecvTimeoutError;
    let cutoff = Instant::now() + Duration::from_secs(3600);
    for recorded in [false, true] {
        let clock = if recorded {
            cutoff - Duration::from_secs(1)
        } else {
            cutoff
        };
        let mut child = Kept::start(
            Command::new("/bin/sh")
                .args(["-c", "exit 3"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null()),
        );
        let pinned = Pinned::child(child.child());
        let (out, err) = (super::Slot::default(), super::Slot::default());
        let readers = super::Readers {
            out: std::sync::Arc::clone(&out),
            err: std::sync::Arc::clone(&err),
            abandoned: std::sync::Arc::default(),
        };
        let interrupt = Interrupt::new();
        if recorded {
            interrupt.record(libc::SIGINT);
        }
        let storing = (
            out.lock().expect("the slot locks"),
            err.lock().expect("the slot locks"),
        );
        let (turned, returned) = std::sync::mpsc::channel();
        let (took, taken) = std::sync::mpsc::channel();
        let (captured, blocked, freed) = std::thread::scope(|scope| {
            let child = child.child();
            let interrupt = &interrupt;
            scope.spawn(move || {
                let mut poll = |child: &mut std::process::Child| child.wait().map(Some);
                let captured = super::turns(
                    child,
                    readers,
                    Some(cutoff),
                    interrupt,
                    &mut poll,
                    &|| clock,
                    &|_| (),
                );
                let _ = turned.send(captured);
            });
            let captured = returned.recv_timeout(WAIT);
            let out = &out;
            scope.spawn(move || {
                let stored = out.lock().expect("the slot locks").is_some();
                let _ = took.send(stored);
            });
            let blocked = taken.recv_timeout(Duration::from_millis(100));
            drop(storing);
            (captured, blocked, taken.recv_timeout(WAIT))
        });
        let captured = captured.expect("the turn returns while both slots are locked for a store");
        if recorded {
            assert_eq!(captured.map(|_| ()), Err(Interrupted(libc::SIGINT)));
        } else {
            assert!(matches!(captured, Ok(Ok(None))), "{captured:?}");
        }
        assert_eq!(
            blocked,
            Err(RecvTimeoutError::Timeout),
            "a blocking take of the slot waits for the lock the turn passed over"
        );
        assert_eq!(
            freed,
            Ok(false),
            "the blocking take gets the empty slot once its lock is free"
        );
        assert!(
            pinned.reaped(),
            "the child {pinned:?} is reaped at the return"
        );
    }
}

/// What a reader's stream does at its first read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Reads {
    Panics,
    Fails,
    Ends,
}

impl std::io::Read for Reads {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Panics => panic!("the stream breaks"),
            Self::Fails => Err(std::io::Error::other("the read fails")),
            Self::Ends => Ok(0),
        }
    }
}

/// A panic on either stream makes `turns` report `a reader thread ended without a result`. A read
/// error on either stream makes it report that error. When both streams reach EOF, `turns` returns
/// output with exit code 3.
#[test]
fn a_reader_thread_that_ends_without_a_result_ends_the_capture_with_its_error() {
    let lost = "a reader thread ended without a result";
    for (out, err, expected) in [
        (Reads::Panics, Reads::Ends, Err(lost)),
        (Reads::Ends, Reads::Panics, Err(lost)),
        (Reads::Fails, Reads::Ends, Err("the read fails")),
        (Reads::Ends, Reads::Fails, Err("the read fails")),
        (Reads::Ends, Reads::Ends, Ok(Some(3))),
    ] {
        let mut child = Kept::start(
            Command::new("/bin/sh")
                .args(["-c", "exit 3"])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null()),
        );
        let pinned = Pinned::child(child.child());
        let abandoned = std::sync::Arc::default();
        let readers = super::Readers {
            out: super::abandonable(Some(out), &abandoned, usize::MAX).expect("the reader starts"),
            err: super::abandonable(Some(err), &abandoned, usize::MAX).expect("the reader starts"),
            abandoned,
        };
        let mut poll = |child: &mut std::process::Child| child.wait().map(Some);
        let captured = super::turns(
            child.child(),
            readers,
            Instant::now().checked_add(WAIT),
            &Interrupt::new(),
            &mut poll,
            &Instant::now,
            &std::thread::sleep,
        )
        .expect("no signal");
        let shown = captured
            .map(|ended| ended.and_then(|(output, _)| output.status.code()))
            .map_err(|error| error.to_string());
        assert_eq!(shown, expected.map_err(str::to_owned), "{out:?} {err:?}");
        assert!(
            pinned.reaped(),
            "the child {pinned:?} is reaped at the return"
        );
    }
}

/// A stream that gives `out` and then its end. Once it has been read, its drop waits until the case
/// lets it go; a stream that reached no reader drops at once.
struct Gated(std::sync::mpsc::Receiver<()>, bool);

impl std::io::Read for Gated {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if std::mem::replace(&mut self.1, true) {
            return Ok(0);
        }
        buffer[..3].copy_from_slice(b"out");
        Ok(3)
    }
}

impl Drop for Gated {
    fn drop(&mut self) {
        if self.1 {
            let _ = self.0.recv();
        }
    }
}

#[test]
fn a_reader_stores_its_result_ahead_of_its_stream_s_close() {
    let (release, gate) = std::sync::mpsc::channel();
    let abandoned = std::sync::Arc::default();
    let read = Gated(gate, false);
    let slot = super::abandonable(Some(read), &abandoned, usize::MAX).expect("the reader starts");
    let begun = Instant::now();
    let stored = loop {
        if let Some(stored) = slot.try_lock().ok().and_then(|mut stored| stored.take()) {
            break stored;
        }
        assert!(
            begun.elapsed() < WAIT,
            "the reader stores its result while its stream's close waits"
        );
        std::thread::sleep(Duration::from_millis(1));
    };
    let whole = matches!(&stored, Ok((bytes, Some(_))) if bytes == b"out");
    assert!(whole, "the stored result is the stream's: {stored:?}");
    drop(release);
}

/// The lock keeps the slot stable while `taken` checks whether the reader still holds a handle.
/// When another holder has the lock, `taken` leaves `held` unchanged regardless of the handle count.
/// When `taken` acquires the lock on an empty slot with only one handle left, `taken` reports
/// `a reader thread ended without a result`. While the reader holds its handle, `taken` treats an
/// empty slot as pending and moves a stored result into `held`.
#[test]
fn a_look_at_a_slot_reads_an_ended_reader_under_the_slot_s_lock_alone() {
    let lost = "a reader thread ended without a result";
    let gone = super::Slot::default();
    let mut held = None;
    let busy = gone.lock().expect("the slot locks");
    let (looked, returned) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            super::taken(&mut held, &gone);
            let _ = looked.send(());
        });
        let returned = returned.recv_timeout(WAIT);
        drop(busy);
        returned.expect("a look at a busy slot returns without the lock");
    });
    assert!(held.is_none(), "a busy lock gives no verdict: {held:?}");
    super::taken(&mut held, &gone);
    let verdict = held.map(|result| result.map_err(|error| error.to_string()));
    assert_eq!(verdict, Some(Err(lost.to_owned())));
    let slot = super::Slot::default();
    let reader = std::sync::Arc::clone(&slot);
    let mut held = None;
    super::taken(&mut held, &slot);
    assert!(
        held.is_none(),
        "a reader with its handle is pending: {held:?}"
    );
    *reader.lock().expect("the slot locks") = Some(Ok((b"out".to_vec(), None)));
    super::taken(&mut held, &slot);
    let taken = held.map(|result| result.map_err(|error| error.to_string()));
    assert_eq!(taken, Some(Ok((b"out".to_vec(), None))));
    drop(reader);
}

#[test]
fn a_zero_limit_returns_an_exited_child_whose_streams_are_the_null_device() {
    for exited in [true, false] {
        let program = if exited {
            "exit 3"
        } else {
            "exec /bin/sleep 600"
        };
        let mut child = Kept::start(
            Command::new("/bin/sh")
                .args(["-c", program])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null()),
        );
        let pinned = Pinned::child(child.child());
        if exited {
            ended(pinned.pid);
        }
        let captured = super::captured_from(child.child(), Duration::ZERO, &Interrupt::new())
            .expect("no signal")
            .expect("the capture reads");
        let shown = captured.map(|output| (output.status.code(), output.stdout, output.stderr));
        assert_eq!(
            shown,
            exited.then(|| (Some(3), Vec::new(), Vec::new())),
            "an exited child gives its output and a running one the limit"
        );
        assert!(
            pinned.reaped(),
            "the child {pinned:?} is reaped at the return"
        );
    }
}

#[test]
fn a_descendant_that_writes_past_the_limit_meets_a_closed_pipe() {
    for (recorded, stream) in [(false, 1), (false, 2), (true, 1), (true, 2)] {
        let scratch = crate::paths::tests::Scratch::new("bounded-writer");
        let marker = scratch.0.join("marker");
        let script = format!(
            "/usr/bin/timeout 60 /bin/sh -c 'trap \"\" PIPE; read -r s < /proc/$$/stat; printf \"%s\\n\" \"$s\" > \"$2.tmp\" && /bin/mv \"$2.tmp\" \"$2\" || exit; while :; do echo x >&{stream} || {{ : > \"$1\"; exit; }}; done' sh \"$1.met\" \"$1\" &\nexit 0"
        );
        let interrupt = Interrupt::new();
        let turned = std::sync::atomic::AtomicBool::new(false);
        let mut held = shell(&script, &marker);
        published(&marker);
        let named = records(&marker).expect("the marker holds the writer's record");
        let writers = descendants(&marker, &named);
        let [writer] = writers.as_slice() else {
            panic!("{writers:?}");
        };
        let captured = if recorded {
            std::thread::scope(|scope| {
                scope.spawn(|| signalled(&interrupt, libc::SIGTERM, &turned, || true));
                watched(held.child(), &interrupt, &turned)
            })
        } else {
            super::captured_from(held.child(), Duration::from_secs(1), &interrupt)
        };
        if recorded {
            assert_eq!(captured.map(|_| ()), Err(Interrupted(libc::SIGTERM)));
        } else {
            assert!(matches!(captured, Ok(Ok(None))), "{captured:?}");
        }
        let begun = Instant::now();
        while !writer.ended() && begun.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            writer.ended(),
            "the writer {writer:?} ends at the closed pipes within {:?}",
            begun.elapsed()
        );
        assert!(
            scratch.0.join("marker.met").exists(),
            "the writer {writer:?} ends at a write that fails and not at its watchdog"
        );
    }
}

/// A watch is refused where its own instant stands [`WATCH_BEGINS`] after its fixture's start, the bound
/// itself, and admitted one nanosecond inside the bound. Each watch holds an instant the case gives it
/// and a file of the case as its record, so the case starts no process and reads no clock twice.
#[test]
fn a_watch_that_begins_late_is_refused() {
    let scratch = crate::paths::tests::Scratch::new("late-watch");
    let record = scratch.0.join("stat");
    std::fs::write(&record, "").expect("the record is written");
    let started = Instant::now();
    let watch = |age: Duration| Member {
        pid: std::process::id(),
        stat: std::fs::File::open(&record).expect("the record opens"),
        since: started + age,
    };
    let late = watch(WATCH_BEGINS);
    let refused = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| late.began(started)));
    let refused = refused.err().expect("a watch at the bound is refused");
    let message = refused.downcast_ref::<String>().expect("a message");
    assert_eq!(
        *message,
        format!(
            "the watch of {} began {WATCH_BEGINS:?} after its fixture's start",
            std::process::id()
        )
    );
    let inside = watch(WATCH_BEGINS - Duration::from_nanos(1)).began(started);
    assert_eq!(
        inside.since,
        started + WATCH_BEGINS - Duration::from_nanos(1)
    );
}

/// `hiding` creates a procfs fixture whose `self/status` exposes this process's `NStgid` while a lookup
/// of a child's `stat` returns `NotFound`, modeling procfs visibility after a child changes user ID.
fn hiding(label: &str) -> crate::paths::tests::Scratch {
    let scratch = crate::paths::tests::Scratch::new(label);
    std::fs::create_dir(scratch.0.join("self")).expect("made");
    let view = format!("NStgid:\t{}\n", std::process::id());
    std::fs::write(scratch.0.join("self/status"), view).expect("written");
    scratch
}

/// `held_ended` polls [`super::held`] for up to [`WAIT`] and returns the first answer other than
/// running, or running at the limit.
fn held_ended(pid: u32) -> super::Held {
    let read = super::polled(WAIT, PAUSE, &|| false, || {
        Ok(Some(super::held(pid)?).filter(|&state| state != super::Held::Running))
    });
    read.expect("the kernel answers")
        .unwrap_or(super::Held::Running)
}

/// `held` reports `Ended(code)` for a normal exit. A child that is running or stopped by `SIGSTOP`
/// yields `Running`; a child killed by `SIGKILL` yields the negated signal number. Two reads in a row
/// give the same end, and a subsequent `try_wait` reaps the child and returns its status. The id 1
/// names a process that is never a child of this one, so `held` yields `Gone` for it.
#[test]
fn the_kernel_s_answer_for_a_child_names_its_end_and_leaves_its_status_for_the_reap() {
    use super::Held as Kernel;
    assert_eq!(super::held(1).expect("the kernel answers"), Kernel::Gone);
    for code in [0, 7] {
        let mut child = Held::new(group_leader(&format!("exit {code}")));
        let pid = child.id();
        assert_eq!(held_ended(pid), Kernel::Ended(code));
        assert_eq!(
            super::held(pid).expect("the kernel answers"),
            Kernel::Ended(code),
            "a second read finds the status the first one left"
        );
        assert!(!child.pinned.reaped(), "two reads left the child unreaped");
        let status = child.try_wait().expect("the wait runs");
        assert_eq!(status.and_then(|status| status.code()), Some(code));
    }
    let mut child = Held::new(group_leader("exec sleep 120"));
    let pid = child.id();
    assert_eq!(
        super::held(pid).expect("the kernel answers"),
        Kernel::Running
    );
    assert!(
        matches!(child.try_wait(), Ok(None)),
        "a running child stays unreaped"
    );
    // SAFETY: `kill` takes two integers and touches no memory of the caller.
    let stopping = unsafe { libc::kill(pid_of(&child), libc::SIGSTOP) };
    assert_eq!(stopping, 0, "the child the case holds takes SIGSTOP");
    let start = Instant::now();
    let stopped = || {
        let record = Stat::read(pid_of(&child)).ok().flatten();
        record.is_some_and(|record| record.state == b'T')
    };
    while !stopped() {
        assert!(start.elapsed() < WAIT, "the child stops within {WAIT:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        super::held(pid).expect("the kernel answers"),
        Kernel::Running,
        "a child that a signal stopped has no end to report"
    );
    child.kill().expect("the child is killed");
    assert_eq!(held_ended(pid), Kernel::Ended(-libc::SIGKILL));
    assert_eq!(
        super::held(pid).expect("the kernel answers"),
        Kernel::Ended(-libc::SIGKILL)
    );
    let status = child.try_wait().expect("the wait runs");
    assert_eq!(
        status.and_then(|status| status.signal()),
        Some(libc::SIGKILL)
    );
}

/// `reported` returns `Running` when `signal` is zero. An exit carries its code and a fatal signal its
/// negated number. A trap, a stop and a continuation read as running: the kernel reports the ptrace
/// stop of a traced child to a `waitid` that names `WEXITED` alone.
#[test]
fn a_report_reads_as_an_end_only_for_an_exit_or_a_fatal_signal() {
    use super::{Held as Kernel, reported};
    let child = libc::SIGCHLD;
    for (signal, code, status, read) in [
        (0, 0, 0, Kernel::Running),
        (0, libc::CLD_EXITED, 3, Kernel::Running),
        (child, libc::CLD_EXITED, 0, Kernel::Ended(0)),
        (child, libc::CLD_EXITED, 3, Kernel::Ended(3)),
        (child, libc::CLD_KILLED, libc::SIGKILL, Kernel::Ended(-9)),
        (child, libc::CLD_DUMPED, libc::SIGSEGV, Kernel::Ended(-11)),
        (child, libc::CLD_TRAPPED, libc::SIGTRAP, Kernel::Running),
        (child, libc::CLD_STOPPED, libc::SIGSTOP, Kernel::Running),
        (child, libc::CLD_CONTINUED, libc::SIGCONT, Kernel::Running),
    ] {
        assert_eq!(reported(signal, code, status), read, "{code}, {status}");
    }
}

/// When `stat` names another parent, `leader_under` returns `Leader::Reaped` even while the child
/// runs. Removing `stat` restores `Leader::Running`.
#[test]
fn a_leader_whose_state_file_is_hidden_reads_as_the_kernel_holds_it() {
    use super::{Leader, leader_under};
    let root = hiding("hidden-leader");
    let own = std::process::id();
    let mut child = Held::new(group_leader("exec sleep 120"));
    let pid = child.id();
    let read = || leader_under(&root.0, pid, own).expect("the state reads");
    assert_eq!(read(), Leader::Running, "a running child with no record");
    let record = root.0.join(pid.to_string());
    std::fs::create_dir(&record).expect("made");
    let elsewhere = stat_line("sh", &stat_fields("S", own + 1, pid, 1));
    std::fs::write(record.join("stat"), elsewhere).expect("written");
    assert_eq!(read(), Leader::Reaped, "a record that names another parent");
    std::fs::remove_file(record.join("stat")).expect("removed");
    assert_eq!(read(), Leader::Running, "the record is hidden again");
    child.kill().expect("the child is killed");
    assert_eq!(held_ended(pid), super::Held::Ended(-libc::SIGKILL));
    assert_eq!(read(), Leader::Exited, "an ended child held unreaped");
    child.wait().expect("the child is reaped");
    assert_eq!(
        leader_under(&root.0, 1, own).expect("the state reads"),
        Leader::Reaped,
        "an id with no record that names no child of this process"
    );
}

/// A group member can outlive the leader and ignore `SIGTERM`. With the exited leader's `stat` hidden,
/// the stop's `SIGKILL` terminates that member and `stop_with` returns the leader's exit status.
#[test]
fn an_exited_leader_whose_state_file_is_hidden_still_gets_its_group_signalled() {
    let scratch = crate::paths::tests::Scratch::new("hidden-group");
    let root = hiding("hidden-view");
    let (mut child, member) = orphaned_member(&scratch.0);
    let (pid, pinned) = (pid_of(&child), Pinned::child(&child));
    let mut sent = Vec::new();
    let mut send = |group: libc::pid_t, signal: i32| {
        sent.push((group, signal, waitable(pid, false)));
        group_signal(&pinned, group, signal)
    };
    let stop = super::GroupStop::new(WAIT, None, Some(WAIT), PAUSE);
    let stopped = stop_under(&mut child, &stop, &root.0, &mut send);
    let reaped = pinned.reaped();
    pinned.released();
    let killed = member.gone(GONE, LIFETIME);
    let unreaped = Some(true);
    assert_eq!(
        sent,
        [
            (pid, libc::SIGTERM, unreaped),
            (pid, libc::SIGKILL, unreaped)
        ],
        "each signal goes to the leader's group while the kernel holds the ended leader"
    );
    assert_eq!(killed, Ok(()), "the member is killed");
    assert!(
        matches!(stopped, Ok(super::GroupStopped::Reaped(status)) if status.code() == Some(0)),
        "the stop reaps the leader: {stopped:?}"
    );
    assert!(reaped, "the leader's pin reads reaped behind the stop");
}

/// `reaped` records the leader's pin state when the stop returns, `asks` the count of the
/// leader-state queries the stop made, and `tries` the count of its waits through the handle.
struct PlantedStop {
    stopped: std::io::Result<super::GroupStopped>,
    sent: Vec<i32>,
    kills: usize,
    asks: usize,
    tries: (usize, usize),
    reaped: bool,
    child: Held,
    pinned: Pinned,
    _second: Second,
}

/// `stopped_on_a_planted_record` starts a leader, kills it and waits for its end where `ended` is
/// true, and runs one stop on a procfs fixture that substitutes a planted `stat` record for the
/// leader's kernel record. The record names `parent` as the parent and the leader's id plus `beside`
/// as the process group; it stands from the start, or from the sender's first call where `late` is
/// true. The sender records each signal request and returns `Ok(true)`. The leader's own identity
/// answers each leader-state query, which `asks` counts, and sends the SIGKILL that `kills` counts.
fn stopped_on_a_planted_record(parent: u32, beside: u32, late: bool, ended: bool) -> PlantedStop {
    let root = hiding("reaped-view");
    let mut child = Held::new(group_leader("exec sleep 120"));
    let second = self::beside(&child);
    let (pid, pinned) = (child.id(), Pinned::child(&child));
    if ended {
        child.kill().expect("the case kills its child");
        assert_eq!(held_ended(pid), super::Held::Ended(-libc::SIGKILL));
    }
    let record = root.0.join(pid.to_string());
    std::fs::create_dir(&record).expect("made");
    let record = record.join("stat");
    let plant = || {
        let line = stat_line("sh", &stat_fields("S", parent, pid + beside, 1));
        std::fs::write(&record, line).expect("written");
    };
    if !late {
        plant();
    }
    let (mut sent, mut kills, mut asks) = (Vec::new(), 0, 0);
    let mut send = |_: libc::pid_t, signal: i32| {
        sent.push(signal);
        if late {
            plant();
        }
        Ok(true)
    };
    let leader = identity(&child);
    let mut kill = || {
        kills += 1;
        leader.kill()
    };
    let mut ask = |asked| {
        asks += 1;
        leader.state(asked)
    };
    let stop = super::GroupStop::new(WAIT, None, Some(WAIT), PAUSE);
    let (stopped, tries) =
        waits_of(|| super::stop_with(&mut child, &stop, &root.0, &mut send, &mut ask, &mut kill));
    let reaped = pinned.reaped();
    PlantedStop {
        stopped,
        sent,
        kills,
        asks,
        tries,
        reaped,
        child,
        pinned,
        _second: second,
    }
}

/// A record that names another parent reads as reaped while the kernel holds the child. Planted from
/// the start for a running child, it ends the stop with `sent` empty; planted by the sender at
/// `SIGTERM`, it ends the stop with `sent` equal to `[SIGTERM]`; planted from the start for an ended
/// child held unreaped, it ends the stop with `sent` empty. Each row returns `InvalidData` with zero
/// calls of `kill`, zero waits through the handle and the leader-state queries of the stop's own
/// path alone: one behind each
/// read of the record and one ahead of the row's SIGTERM. A cleanup would add a query. The kernel
/// still holds the child until the case reaps it.
#[test]
fn a_leader_that_reads_as_reaped_while_its_child_runs_gets_no_signal() {
    let runs = "its wait finds the child running";
    let other = std::process::id() + 1;
    for (name, late, ended, signals, asks, found) in [
        ("at entry", false, false, &[][..], 1, runs),
        ("in a grace", true, false, &[libc::SIGTERM][..], 3, runs),
        (
            "an ended child",
            false,
            true,
            &[][..],
            1,
            "the kernel holds an ended child at its id",
        ),
    ] {
        let left = stopped_on_a_planted_record(other, 0, late, ended);
        unreaped(&left.pinned, name);
        let mut child = left.child;
        let error = left.stopped.expect_err(name);
        let words = format!("the leader's state reads as reaped while {found}");
        assert_eq!(
            (error.kind(), error.to_string()),
            (std::io::ErrorKind::InvalidData, words),
            "{name}"
        );
        assert_eq!(
            (left.sent.as_slice(), left.kills, left.asks, left.tries),
            (signals, 0, asks, (0, 0)),
            "{name}"
        );
        let held = waitable(pid_of(&child), false);
        assert_eq!(held, Some(ended), "{name}: the kernel holds the child");
        if !ended {
            child.kill().expect("the case kills its child");
        }
        let status = child.wait().expect("the case reaps its child");
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{name}");
        left.pinned.released();
    }
}

/// A record that names this process as parent and another group fails the stop's first read with
/// `InvalidData`. Cleanup requests group `SIGKILL`, calls `kill` once, and reaps the leader with
/// one wait through the handle.
#[test]
fn a_refused_record_of_a_running_child_is_followed_by_the_cleanup() {
    let mut left = stopped_on_a_planted_record(std::process::id(), 1, false, false);
    let error = left
        .stopped
        .expect_err("a record of another group is refused");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    let text = error.to_string();
    assert!(text.contains("names the process group"), "{text}");
    assert_eq!(
        (left.sent.as_slice(), left.kills, left.tries),
        (&[libc::SIGKILL][..], 1, (1, 0))
    );
    assert!(left.asks >= 4, "the cleanup asks: {} queries", left.asks);
    assert!(left.reaped, "the cleanup reaps the leader");
    let status = left.child.wait().expect("the child's status reads");
    assert_eq!(status.signal(), Some(libc::SIGKILL));
    left.pinned.released();
}

/// The script of a leader that blocks in the shell's `read` builtin on its standard input.
const READS: &str = "read line";

/// `piped_command` returns a command configured to run `script` in a shell leading its own
/// process group, with a pipe as its standard input. The command removes `TMOUT` from the shell's
/// environment: bash takes an exported `TMOUT` as the timeout of `read`.
fn piped_command(script: &str) -> Command {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new("sh");
    command
        .args(["-c", script])
        .env_remove("TMOUT")
        .stdin(std::process::Stdio::piped())
        .process_group(0);
    command
}

/// `lingerer` starts a leader that runs [`READS`] and returns it with the writer of its pipe,
/// taken out of the handle. Holding the writer keeps the leader's `read` blocked, whatever the
/// stop does with the handle's streams; a signal the leader takes can still end it. The leader's
/// `read` ends once the writer closes, as when the case drops it or the test process ends.
fn lingerer() -> (Held, Option<std::process::ChildStdin>) {
    let mut child = piped(READS);
    let writer = child.stdin.take();
    (child, writer)
}

/// `limited` starts `command` under a process limit of zero, which a hook sets in the child alone
/// between fork and exec, before the hook that `exec_last` registers.
fn limited(mut command: Command) -> Held {
    use std::os::unix::process::CommandExt;
    // SAFETY: the hook runs in the forked child ahead of the hook that `exec_last` registers and
    // passes a stack-local `rlimit` to `setrlimit`, which in glibc is one system call that takes
    // no lock and allocates nothing. If `setrlimit` fails, the hook returns
    // `std::io::Error::last_os_error()`, which reads `errno` alone.
    unsafe {
        command.pre_exec(|| {
            let none = libc::rlimit {
                rlim_cur: 0,
                rlim_max: 0,
            };
            match libc::setrlimit(libc::RLIMIT_NPROC, &none) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            }
        });
    }
    super::exec_last(&mut command, super::Environment::Inherited).expect("the last hook registers");
    sole_waiter();
    Held::new(command.spawn().expect("the child starts"))
}

/// The test starts [`READS`] with [`limited`], and the leader's limits file shows a soft and a
/// hard process limit of zero. With the writer open and the pipe empty the kernel reads the
/// leader as running, and it exits with `read`'s status 1 once the writer closes. A second leader
/// exits with status 0 after reading a line while the writer stays open. Both leaders write
/// nothing to their standard error, where a shell reports a start that failed.
///
/// The control starts `timeout 5 true` under the same limit, a program that forks once. Where
/// the limit binds the runner's user, the fork fails and the control exits with nonzero status.
/// `limited` sets `RLIMIT_NPROC` in each child. If the control exits with 0, as under the
/// superuser, the case prints that the limit did not bind.
#[test]
fn a_lingering_leader_runs_under_a_process_limit_of_zero_until_its_pipe_s_writer_closes() {
    use std::io::{Read, Write};
    let (null, piped) = (std::process::Stdio::null, std::process::Stdio::piped);
    let start = || {
        let mut command = piped_command(READS);
        command.stderr(piped());
        limited(command)
    };
    let said = |mut child: Held| {
        let mut said = String::new();
        let stream = child.stderr.as_mut().expect("the leader's standard error");
        stream.read_to_string(&mut said).expect("the stream reads");
        said
    };
    let mut child = start();
    let writer = child.stdin.take().expect("the leader's pipe");
    let limits = std::fs::read_to_string(format!("/proc/{}/limits", child.id()));
    let limits = limits.expect("the leader's limits read");
    let processes = limits
        .lines()
        .find_map(|line| line.strip_prefix("Max processes"));
    let processes: Vec<&str> = processes.unwrap_or_default().split_whitespace().collect();
    assert_eq!(processes.get(..2), Some(&["0", "0"][..]), "{limits}");
    let state = super::held(child.id()).expect("the kernel answers");
    assert_eq!(state, super::Held::Running, "the writer is open");
    drop(writer);
    assert_eq!(held_ended(child.id()), super::Held::Ended(1), "at EOF");
    assert_eq!(said(child), "", "at EOF");

    let mut child = start();
    let mut writer = child.stdin.take().expect("the leader's pipe");
    writer.write_all(b"x\n").expect("the line is written");
    assert_eq!(held_ended(child.id()), super::Held::Ended(0), "at a line");
    assert_eq!(said(child), "", "at a line");
    drop(writer);

    let mut forks = Command::new("timeout");
    forks.args(["5", "true"]).stdout(null()).stderr(null());
    let control = limited(forks);
    if held_ended(control.id()) == super::Held::Ended(0) {
        eprintln!("the process limit of zero did not bind this runner's user");
    }
}

/// `under_a_watchdog` runs `stop` on a thread of its own and returns `Some(result)` where the
/// thread reports within `limit`. At the limit it closes the pipe writer in `alive`, which ends
/// the leader's `read` in [`READS`]. It then waits for the thread and returns `None`.
fn under_a_watchdog<T: Send>(
    alive: &mut Option<std::process::ChildStdin>,
    limit: Duration,
    stop: impl FnOnce() -> T + Send,
) -> Option<T> {
    std::thread::scope(|scope| {
        let (done, returned) = std::sync::mpsc::channel();
        scope.spawn(move || done.send(stop()));
        let result = returned.recv_timeout(limit).ok();
        if result.is_none() {
            drop(alive.take());
        }
        result
    })
}

/// `unbounded` runs a stop with a grace of 50 ms and an unbounded reap under
/// [`under_a_watchdog`] with
/// [`WAIT`] as the limit, with a second grace where `second` is true. `leader`, the identity of
/// `child`, answers the stop's leader-state queries, and `alive` holds the writer of the child's
/// pipe.
fn unbounded(
    child: &mut std::process::Child,
    leader: &super::Identity,
    alive: &mut Option<std::process::ChildStdin>,
    second: bool,
    send: &mut (dyn FnMut(libc::pid_t, i32) -> std::io::Result<bool> + Send),
    kill: &mut (dyn FnMut() -> std::io::Result<()> + Send),
) -> Option<std::io::Result<super::GroupStopped>> {
    under_a_watchdog(alive, WAIT, move || {
        let stop = super::GroupStop::new(Duration::from_millis(50), None, None, PAUSE);
        let stop = if second {
            stop.with_second_grace()
        } else {
            stop
        };
        let mut ask = |asked| leader.state(asked);
        super::stop_with(child, &stop, Path::new("/proc"), send, &mut ask, kill)
    })
}

/// A stop with an unbounded reap waits for its leader to exit after `kill` reports success. The
/// `send` and `kill` callbacks report success while leaving the leader running, so the stop keeps
/// waiting. At 2 s, the watchdog closes the pipe writer. Before it returns `None`, the
/// leader's `read` ends, and the stop reaps the leader with `read`'s status 1.
#[test]
fn a_watched_stop_that_waits_on_a_running_leader_is_released_at_the_limit() {
    let (mut child, mut alive) = lingerer();
    let leader = identity(&child);
    let mut kills = 0;
    let handle = &mut child.child;
    let stopped = under_a_watchdog(&mut alive, Duration::from_secs(2), || {
        let stop = super::GroupStop::new(Duration::from_millis(50), None, None, PAUSE);
        let mut send = |_: libc::pid_t, _: i32| Ok(true);
        let mut ask = |asked| leader.state(asked);
        let mut kill = || {
            kills += 1;
            Ok(())
        };
        super::stop_with(
            handle,
            &stop,
            Path::new("/proc"),
            &mut send,
            &mut ask,
            &mut kill,
        )
    });
    assert!(stopped.is_none(), "the limit passed: {stopped:?}");
    assert_eq!((kills, alive.is_none()), (1, true));
    assert!(child.pinned.reaped(), "the released stop reaped the leader");
    let status = child.try_wait().expect("the handle holds its status");
    assert_eq!(status.and_then(|status| status.code()), Some(1));
}
fn refusal(code: i32) -> std::io::Error {
    std::io::Error::from_raw_os_error(code)
}

/// `killed_then` sends SIGKILL through `leader`, the identity of the child `pid`, waits until the
/// kernel reads that child as ended by SIGKILL and held unreaped, and returns the error `code`: the
/// answer of a `kill` whose signal ended the leader and whose result reports a failure.
fn killed_then(leader: &super::Identity, pid: u32, code: i32) -> std::io::Result<()> {
    leader.kill()?;
    assert_eq!(held_ended(pid), super::Held::Ended(-libc::SIGKILL));
    Err(refusal(code))
}

/// `refused_differently` returns `EPERM` for SIGTERM and `EBUSY` for every other signal, so a
/// stop's first refusal differs from its later ones.
fn refused_differently(_: libc::pid_t, signal: i32) -> std::io::Result<bool> {
    Err(refusal(if signal == libc::SIGTERM {
        libc::EPERM
    } else {
        libc::EBUSY
    }))
}

/// A caller may lack permission to signal a leader that runs under another user id. The group's
/// SIGTERM returns `EPERM`, the cleanup's SIGKILL to the group returns `EBUSY` and the leader's
/// own SIGKILL returns `EACCES`: the stop returns `EPERM`, the first of the three, and the pin
/// reads the child as running and unreaped.
///
/// The row with a reap's bound of [`WAIT`] counts the stop's questions to the leader's identity:
/// behind the entry read, ahead of SIGTERM, at the cleanup's start, behind the cleanup's group
/// signal and behind the refused SIGKILL, five in all. A stop that waited for the leader's end
/// under that bound would ask once more at each poll. The row runs under a watchdog of twice the
/// bound.
#[test]
fn a_stop_whose_every_signal_is_refused_returns_its_first_error_and_leaves_the_child() {
    {
        let (mut child, mut alive) = lingerer();
        let leader = identity(&child);
        let (mut sent, mut kills) = (Vec::new(), 0);
        let stopped = unbounded(
            &mut child,
            &leader,
            &mut alive,
            false,
            &mut |group, signal| {
                sent.push(signal);
                refused_differently(group, signal)
            },
            &mut || {
                kills += 1;
                Err(refusal(libc::EACCES))
            },
        );
        let stopped = stopped.expect("the stop returns while the child it could not signal runs");
        let error = stopped.expect_err("the refused signal is the stop's error");
        assert_eq!(error.raw_os_error(), Some(libc::EPERM));
        assert_eq!((sent.as_slice(), kills), (&TERM_KILL[..], 1));
        let left = (!child.pinned.reaped()).then(|| child.pinned.ended());
        assert_eq!(left, Some(false), "the child runs on, unreaped");
    }
    let (mut child, mut alive) = lingerer();
    let leader = identity(&child);
    let (mut sent, mut kills, mut asks) = (Vec::new(), 0, 0);
    let handle = &mut child.child;
    let stopped = under_a_watchdog(&mut alive, 2 * WAIT, || {
        let bounded = super::GroupStop::new(WAIT, None, Some(WAIT), PAUSE);
        super::stop_with(
            handle,
            &bounded,
            Path::new("/proc"),
            &mut |group, signal| {
                sent.push(signal);
                refused_differently(group, signal)
            },
            &mut |asked| {
                asks += 1;
                leader.state(asked)
            },
            &mut || {
                kills += 1;
                Err(refusal(libc::EACCES))
            },
        )
    });
    let stopped = stopped.expect("the stop returns within twice its reap's bound");
    let error = stopped.expect_err("the refused signal is the stop's error");
    assert_eq!(error.raw_os_error(), Some(libc::EPERM));
    assert_eq!((sent.as_slice(), kills, asks), (&TERM_KILL[..], 1, 5));
    let left = (!child.pinned.reaped()).then(|| child.pinned.ended());
    assert_eq!(left, Some(false), "the child runs on, unreaped");
}

/// With an unbounded reap, the stop returns the first refusal, `EPERM`, with the leader reaped
/// and its SIGKILL status in the handle. A second member remains in the leader's process group,
/// so the leader's id stays in use behind the reap.
#[test]
fn a_stop_whose_group_signals_are_refused_kills_and_reaps_its_leader() {
    let (mut child, mut alive) = lingerer();
    let _second = beside(&child);
    let leader = identity(&child);
    let stopped = unbounded(
        &mut child,
        &leader,
        &mut alive,
        false,
        &mut refused_differently,
        &mut || leader.kill(),
    );
    let stopped = stopped.expect("the stop returns once the killed child is reaped");
    let error = stopped.expect_err("the refused signal is the stop's error");
    assert_eq!(error.raw_os_error(), Some(libc::EPERM));
    assert!(child.pinned.reaped(), "the stop reaped the child");
    let status = child.try_wait().expect("the wait runs");
    let status = status.expect("the stop holds the child's status");
    assert_eq!(status.signal(), Some(libc::SIGKILL));
}

/// `killpg` succeeds when one member of the group takes the signal, so a group signal that succeeds
/// can leave the leader running. When the leader's `kill` returns `EPERM`, the stop propagates
/// `EPERM` while the child continues running. If the leader has already exited, the stop returns
/// `GroupStopped::Reaped` with the saved status, and the stop calls `kill` zero times.
#[test]
fn an_unbounded_reap_follows_a_sigkill_to_the_leader_itself() {
    {
        let (mut child, mut alive) = lingerer();
        let leader = identity(&child);
        let (mut sent, mut kills) = (Vec::new(), 0);
        let stopped = unbounded(
            &mut child,
            &leader,
            &mut alive,
            false,
            &mut |_, signal| {
                sent.push(signal);
                Ok(true)
            },
            &mut || {
                kills += 1;
                Err(refusal(libc::EPERM))
            },
        );
        let stopped = stopped.expect("the stop returns while the leader it could not signal runs");
        let error = stopped.expect_err("the refused signal is the stop's error");
        assert_eq!(error.raw_os_error(), Some(libc::EPERM));
        assert_eq!(sent, [libc::SIGTERM, libc::SIGKILL, libc::SIGKILL]);
        assert_eq!(kills, 2, "ahead of the reap and behind the error");
        let left = (!child.pinned.reaped()).then(|| child.pinned.ended());
        assert_eq!(left, Some(false), "the child runs on, unreaped");
    }
    {
        let (mut child, mut alive) = lingerer();
        let leader = identity(&child);
        let mut sent = Vec::new();
        let stopped = unbounded(
            &mut child,
            &leader,
            &mut alive,
            false,
            &mut |_, signal| {
                sent.push(signal);
                Ok(true)
            },
            &mut || leader.kill(),
        );
        let stopped = stopped.expect("the stop returns once the killed leader is reaped");
        assert!(
            matches!(stopped, Ok(super::GroupStopped::Reaped(status)) if status.signal() == Some(libc::SIGKILL)),
            "{stopped:?}"
        );
        assert!(child.pinned.reaped(), "the stop reaped the killed leader");
        assert_eq!(sent, TERM_KILL);
    }
    let mut child = Held::new(group_leader("exit 3"));
    assert_eq!(held_ended(child.id()), super::Held::Ended(3));
    let leader = identity(&child);
    let mut kills = 0;
    let (mut send, mut kill) = (
        |_: libc::pid_t, _: i32| Ok(true),
        || {
            kills += 1;
            Ok(())
        },
    );
    let stopped = unbounded(&mut child, &leader, &mut None, false, &mut send, &mut kill);
    let stopped = stopped.expect("the stop returns the status of the exited leader");
    assert!(
        matches!(stopped, Ok(super::GroupStopped::Reaped(status)) if status.code() == Some(3)),
        "{stopped:?}"
    );
    assert!(child.pinned.reaped(), "the stop reaped the exited leader");
    assert_eq!(kills, 0, "an exited leader gets no signal of its own");
}

/// With a bounded reap and [`super::GroupStop::with_leader_kill`], the stop calls `kill` after the
/// group signal requests, as an unbounded reap does. When `kill` returns `EPERM` while every group
/// request succeeds, the stop returns `EPERM` with the leader running. When `kill` succeeds and the
/// leader still runs at the reap's bound, the stop returns `GroupStopped::Running` with the leader
/// unreaped. The control is the same bounded stop without the leader kill, which calls `kill` zero
/// times and reaches the bound.
#[test]
fn a_bounded_reap_with_the_leader_kill_signals_the_leader_itself() {
    let reap = Duration::from_millis(200);
    for (row, kills_leader, refused, wanted) in [
        ("a refused kill", true, true, 2),
        ("a kill the leader outlives", true, false, 1),
        ("the control", false, false, 0),
    ] {
        let (mut child, mut alive) = lingerer();
        let leader = identity(&child);
        let (mut sent, mut kills) = (Vec::new(), 0);
        let stopped = under_a_watchdog(&mut alive, WAIT, || {
            let stop = super::GroupStop::new(Duration::from_millis(50), None, Some(reap), PAUSE);
            let stop = if kills_leader {
                stop.with_leader_kill()
            } else {
                stop
            };
            let mut send = |_: libc::pid_t, signal| {
                sent.push(signal);
                Ok(true)
            };
            let mut ask = |asked| leader.state(asked);
            let mut kill = || {
                kills += 1;
                if refused {
                    Err(refusal(libc::EPERM))
                } else {
                    Ok(())
                }
            };
            super::stop_with(
                &mut child,
                &stop,
                Path::new("/proc"),
                &mut send,
                &mut ask,
                &mut kill,
            )
        });
        let stopped = stopped.unwrap_or_else(|| panic!("{row}: the stop returns within {WAIT:?}"));
        if refused {
            let error = stopped.expect_err("the refused kill is the stop's error");
            assert_eq!(error.raw_os_error(), Some(libc::EPERM), "{row}");
        } else {
            assert!(
                matches!(stopped, Ok(super::GroupStopped::Running)),
                "{row}: {stopped:?}"
            );
        }
        assert_eq!(kills, wanted, "{row}");
        assert_eq!(sent.first(), Some(&libc::SIGTERM), "{row}");
        let left = (!child.pinned.reaped()).then(|| child.pinned.ended());
        assert_eq!(left, Some(false), "{row}: the leader runs on, unreaped");
    }
}

/// The stop returns `ESRCH` after requesting `SIGTERM` and `SIGKILL` for the group, calling `kill`
/// once, and making six leader-state checks. The final check follows the `ESRCH` that `kill`
/// returned; `held.tries` equals `(0, 0)`. A running leader remains unreaped. If `kill` ends the
/// leader before returning `ESRCH`, the waiter can still reap the leader and obtain its status.
/// Each of the six checks asks with `Asked::Now`: the rows answer `Asked::AtEnd` with `EDEADLK`
/// before the question reaches the kernel, so a stop that asked for the leader's end would fail
/// the row at once.
#[test]
fn a_child_the_kernel_holds_behind_esrch_from_its_own_sigkill_ends_the_stop_at_once() {
    let at_once = |_: usize, asked: super::Asked| {
        (asked == super::Asked::AtEnd).then(|| Err(refusal(libc::EDEADLK)))
    };
    let unfound = Planted {
        bounded: false,
        kill: Kill::Refused(libc::ESRCH),
        ..PLAIN
    };
    let felled = Planted {
        kill: Kill::Felled(libc::ESRCH),
        ..unfound
    };
    for (name, planted, left) in [
        ("running", unfound, Some(false)),
        ("ended by the kill", felled, Some(true)),
    ] {
        let held = stopped_on_answers(planted, &at_once);
        let error = held.stopped.as_ref().expect_err(name);
        assert_eq!(error.raw_os_error(), Some(libc::ESRCH), "{name}: {held:?}");
        assert_eq!(
            (held.sent.as_slice(), held.kills, held.asks, held.tries),
            (&TERM_KILL[..], 1, 6, (0, 0)),
            "{name}"
        );
        assert_eq!(held.waits, [], "{name}: questions that wait for the end");
        assert_eq!(held.left, left, "{name}: the leader behind the stop");
    }
}

fn piped(script: &str) -> Held {
    sole_waiter();
    let leader = piped_command(script).spawn();
    Held::new(leader.expect("the leader starts"))
}

/// An unbounded reap closes the child's piped stdin when `try_wait` returns the leader's exit status,
/// matching `Child::wait`. When the kill callback observes the leader's `SIGKILL` exit and then
/// returns `ESRCH`, the stop returns that error and the handle retains stdin. With a reap bound, the
/// exited leader's handle retains stdin.
#[test]
fn an_unbounded_reap_that_finds_the_leader_ended_closes_its_piped_stdin() {
    let procfs = Path::new("/proc");
    let grace = Duration::from_millis(50);
    for (reap, open) in [(None, false), (Some(WAIT), true)] {
        let mut child = piped("exit 3");
        assert_eq!(held_ended(child.id()), super::Held::Ended(3));
        let stop = super::GroupStop::new(grace, None, reap, PAUSE);
        let leader = identity(&child);
        let mut ask = |asked| leader.state(asked);
        let mut kill = || Ok(());
        let mut send = |_: libc::pid_t, _: i32| Ok(true);
        let stopped = super::stop_with(&mut child, &stop, procfs, &mut send, &mut ask, &mut kill);
        assert!(
            matches!(stopped, Ok(super::GroupStopped::Reaped(status)) if status.code() == Some(3)),
            "{reap:?}: {stopped:?}"
        );
        assert!(
            child.pinned.reaped(),
            "{reap:?}: the stop reaped the leader"
        );
        assert_eq!(child.stdin.is_some(), open, "{reap:?}");
    }

    let child = piped("exec sleep 30");
    let pinned = Pinned::child(&child);
    let mut child = child;
    let (pid, leader) = (child.id(), identity(&child));
    let mut ask = |asked| leader.state(asked);
    let mut kill = || killed_then(&leader, pid, libc::ESRCH);
    let stop = super::GroupStop::new(grace, None, None, PAUSE);
    let mut send = |_: libc::pid_t, _: i32| Ok(true);
    let stopped = super::stop_with(&mut child, &stop, procfs, &mut send, &mut ask, &mut kill);
    unreaped(&pinned, "behind ESRCH");
    let error = stopped.expect_err("a child the kernel holds behind ESRCH is a fault");
    assert_eq!(error.raw_os_error(), Some(libc::ESRCH));
    assert!(child.stdin.is_some(), "behind ESRCH");
    let status = child.wait().expect("the case reaps its child");
    assert_eq!(status.signal(), Some(libc::SIGKILL));
    pinned.released();
}

/// A signal that finds the group empty leads to the reap. With an unbounded reap, a leader that still
/// runs after leaving its group receives `SIGKILL` at its own PID. The stop returns
/// `GroupStopped::Reaped` with signal `SIGKILL` whether `SIGTERM` or the `SIGKILL` before the second
/// grace finds the group empty. In the control, every group signal reports success, so the stop
/// requests `SIGTERM`, `SIGKILL` before the second grace, and a final `SIGKILL`.
#[test]
fn a_leader_that_runs_behind_an_empty_group_is_killed_ahead_of_an_unbounded_reap() {
    let thrice = &[libc::SIGTERM, libc::SIGKILL, libc::SIGKILL][..];
    for (second, empty, signals) in [
        (false, libc::SIGTERM, &[libc::SIGTERM][..]),
        (true, libc::SIGKILL, &TERM_KILL[..]),
        (true, 0, thrice),
    ] {
        let (mut child, mut alive) = lingerer();
        let leader = identity(&child);
        let mut sent = Vec::new();
        let stopped = unbounded(
            &mut child,
            &leader,
            &mut alive,
            second,
            &mut |_, signal| {
                sent.push(signal);
                Ok(signal != empty)
            },
            &mut || leader.kill(),
        );
        let stopped = stopped.expect("the stop returns once the killed leader is reaped");
        assert!(
            matches!(stopped, Ok(super::GroupStopped::Reaped(status)) if status.signal() == Some(libc::SIGKILL)),
            "{empty}: {stopped:?}"
        );
        assert!(child.pinned.reaped(), "{empty}: the stop reaped the leader");
        assert_eq!(sent, signals, "{empty}");
    }
}

/// If adding the grace or reap bound to the monotonic clock reading overflows, the stop returns
/// `InvalidInput` ahead of SIGTERM. The stop's cleanup then sends `SIGKILL` to the group and to the
/// leader. Here the group's signal reports success and delivers nothing, so the leader's status comes
/// from the `SIGKILL` sent to its PID, and cleanup reaps the leader. The cleanup's wait under a
/// refused reap's bound lasts until the leader ends, so each stop runs under a watchdog of
/// [`WAIT`] that closes the leader's pipe.
#[test]
fn a_bound_past_the_clock_s_range_is_refused_ahead_of_the_first_signal() {
    for (name, grace, reap) in [
        ("grace", Duration::MAX, WAIT),
        ("reap", WAIT, Duration::MAX),
    ] {
        let (mut child, mut alive) = lingerer();
        let _second = beside(&child);
        let pinned = Pinned::child(&child);
        let leader = identity(&child);
        let handle = &mut child.child;
        let returned = under_a_watchdog(&mut alive, WAIT, || {
            let (mut sent, mut kills) = (Vec::new(), 0);
            let mut send = |_: libc::pid_t, signal: i32| {
                sent.push(signal);
                Ok(true)
            };
            let mut ask = |asked| leader.state(asked);
            let mut kill = || {
                kills += 1;
                leader.kill()
            };
            let stop = super::GroupStop::new(grace, None, Some(reap), PAUSE);
            let procfs = Path::new("/proc");
            let stopped = super::stop_with(handle, &stop, procfs, &mut send, &mut ask, &mut kill);
            (stopped, sent, kills)
        });
        let reaped = pinned.reaped();
        pinned.released();
        let Some((stopped, sent, kills)) = returned else {
            panic!("{name}: the stop ran past {WAIT:?} and the watchdog released it");
        };
        let error = stopped.expect_err(name);
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput, "{name}");
        assert_eq!((sent, kills), (vec![libc::SIGKILL], 1), "{name}");
        assert!(reaped, "{name}: the cleanup reaps");
        let status = child.wait().expect("the case reaps its child");
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{name}");
    }
}

/// `stop_group` itself refuses a grace of `Duration::MAX` with `InvalidInput` and runs its cleanup on
/// the real procfs: the leader's pin reads as reaped when the call returns.
#[test]
fn a_refused_bound_of_the_real_stop_is_followed_by_its_cleanup() {
    let mut child = Held::new(group_leader("exec sleep 120"));
    let _second = beside(&child);
    let pinned = Pinned::child(&child);
    let stop = super::GroupStop::new(Duration::MAX, None, Some(WAIT), PAUSE);
    let stopped = super::stop_group(&mut child, &stop);
    let reaped = pinned.reaped();
    pinned.released();
    let error = stopped.expect_err("a grace past the clock's range");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert!(reaped, "the cleanup reaps the leader");
    let status = child.wait().expect("the child's status reads");
    assert_eq!(status.signal(), Some(libc::SIGKILL));
}

/// An `io::Error` that `?` converts is a [`super::Fault::Cleanup`], so a failed wait or reap inside
/// the stop triggers cleanup.
#[test]
fn an_error_converted_by_the_question_mark_keeps_the_cleanup() {
    let fault = super::Fault::from(refusal(libc::EIO));
    assert!(
        matches!(fault, super::Fault::Cleanup(error) if error.raw_os_error() == Some(libc::EIO))
    );
}

/// A stop whose group signals are refused runs its cleanup, whose `kill` here ends the leader and
/// then returns an error. After `EACCES` the cleanup's one `try_wait` reaps the ended leader. After
/// `ESRCH` the leader's pin still reads unreaped when the stop returns, and the case's own wait takes
/// the leader's status. Both rows record SIGTERM and the cleanup's SIGKILL for the group and return
/// the first refusal, `EPERM`. The stop asks the leader's identity four times up to its `kill`;
/// only `EACCES` triggers a fifth identity check.
#[test]
fn a_cleanup_whose_own_sigkill_returns_esrch_leaves_the_status_in_place() {
    let stop = super::GroupStop::new(WAIT, None, Some(WAIT), PAUSE);
    for (name, code, reaps) in [
        ("refused", libc::EACCES, true),
        ("unfound", libc::ESRCH, false),
    ] {
        let (mut child, _alive) = lingerer();
        let _second = beside(&child);
        let pinned = Pinned::child(&child);
        let (pid, leader) = (child.id(), identity(&child));
        let (mut sent, mut kills, mut asks) = (Vec::new(), 0, 0);
        let (stopped, waits) = waits_of(|| {
            super::stop_with(
                &mut child,
                &stop,
                Path::new("/proc"),
                &mut |group, signal| {
                    sent.push(signal);
                    refused_differently(group, signal)
                },
                &mut |asked| {
                    asks += 1;
                    leader.state(asked)
                },
                &mut || {
                    kills += 1;
                    killed_then(&leader, pid, code)
                },
            )
        });
        let reaped = pinned.reaped();
        if !reaps {
            unreaped(&pinned, name);
        }
        let error = stopped.expect_err(name);
        assert_eq!(error.raw_os_error(), Some(libc::EPERM), "{name}");
        let behind = usize::from(reaps);
        assert_eq!(
            (sent.as_slice(), kills, asks, waits),
            (&TERM_KILL[..], 1, 4 + behind, (behind, 0)),
            "{name}"
        );
        assert_eq!(reaped, reaps, "{name}: the cleanup reaped the leader");
        let status = child.wait().expect("the case reaps its child");
        assert_eq!(status.signal(), Some(libc::SIGKILL), "{name}");
        pinned.released();
    }
}

/// `leader_under` queries the kernel when a released task's record lists parent `0` and process
/// group `-1`: an id that names no child of this process reads as reaped, a running child as
/// running, and an ended child held unreaped as exited. A record of the running child with one of
/// the two values alone follows the ordinary parent and group checks: `leader_under` returns
/// `Leader::Reaped` for parent `0` with the child's own group and reports "holds no process
/// group" for this process as parent with group `-1`. A stop on a procfs that shows a released
/// task's record
/// for its leader sends `SIGTERM` then `SIGKILL` to the group and reaps the leader with `SIGTERM`
/// status.
#[test]
fn a_released_task_s_record_reads_as_the_kernel_holds_the_child() {
    use super::{Leader, leader_under};
    let root = hiding("released-record");
    let own = std::process::id();
    let plant = |pid: u32, parent: u32, group: &str| {
        let mut fields = stat_fields("X", parent, 0, 0);
        group.clone_into(&mut fields[2]);
        let record = root.0.join(pid.to_string());
        std::fs::create_dir_all(&record).expect("made");
        std::fs::write(record.join("stat"), stat_line("sh", &fields)).expect("written");
    };
    let read = |pid: u32| leader_under(&root.0, pid, own).expect("the state reads");
    plant(1, 0, "-1");
    assert_eq!(read(1), Leader::Reaped, "the id 1 names no child here");
    let mut child = ending_at_term();
    let (pid, pinned) = (child.id(), Pinned::child(&child));
    plant(pid, 0, &pid.to_string());
    assert_eq!(read(pid), Leader::Reaped, "parent 0 with the child's group");
    plant(pid, own, "-1");
    let refused = leader_under(&root.0, pid, own).expect_err("this parent with group -1");
    let words = format!("{}/{pid}/stat holds no process group", root.0.display());
    assert_eq!(refused.to_string(), words);
    plant(pid, 0, "-1");
    assert_eq!(read(pid), Leader::Running, "a running child");
    let mut sent = Vec::new();
    let mut send = |group: libc::pid_t, signal: i32| {
        sent.push((signal, read(pid)));
        group_signal(&pinned, group, signal)
    };
    let stop = super::GroupStop::new(WAIT, None, Some(WAIT), PAUSE);
    let stopped = stop_under(&mut child, &stop, &root.0, &mut send);
    let reaped = pinned.reaped();
    pinned.released();
    assert_eq!(
        sent,
        [
            (libc::SIGTERM, Leader::Running),
            (libc::SIGKILL, Leader::Exited)
        ]
    );
    assert!(
        matches!(stopped, Ok(super::GroupStopped::Reaped(status)) if status.signal() == Some(libc::SIGTERM)),
        "{stopped:?}"
    );
    assert!(reaped, "the stop reaps the leader");
}

/// The record of the leader's id that a stop of [`stopped_on_answers`] reads.
#[derive(Clone, Copy, Debug)]
enum Shows {
    /// The kernel's `/proc`.
    Kernel,
    /// The procfs fixture yields `NotFound` when the stop looks up the leader's state file.
    Hidden,
    /// A record with parent `0` and process group `-1`, as of a task the kernel has released.
    Released,
    /// A record that names this process as parent and another process group.
    OtherGroup,
}

/// What one stop of [`stopped_on_answers`] is given.
#[derive(Clone, Copy, Debug)]
struct Planted {
    shows: Shows,
    /// The case kills the leader and holds it unreaped ahead of the stop.
    ended: bool,
    /// When `bounded` is true, the case limits the reap to 50 ms.
    bounded: bool,
    /// The stop has a second grace.
    second: bool,
    /// The sender returns `EPERM` for SIGTERM.
    refused: bool,
    kill: Kill,
}

/// [`stopped_on_answers`] counts each `kill` call before applying the selected `Kill` behavior.
#[derive(Clone, Copy, Debug)]
enum Kill {
    /// `kill` sends SIGKILL through the leader's identity and returns that result.
    Sent,
    /// `kill` returns this error code and leaves the leader as it is.
    Refused(i32),
    /// `kill` sends SIGKILL through the leader's identity, waits until [`super::held`] reads the
    /// leader by its id as ended by SIGKILL, and returns this error code. A failed send returns
    /// its own error.
    Felled(i32),
}

const PLAIN: Planted = Planted {
    shows: Shows::Kernel,
    ended: false,
    bounded: true,
    second: false,
    refused: false,
    kill: Kill::Refused(libc::EPERM),
};

/// `waits` holds the numbers of the queries the stop made with `Asked::AtEnd`, and `tries` holds
/// the stop's polls and blocking waits through the leader's handle. `left` is what the
/// fixture's pin reads of the leader when the stop has returned: `None` for a reaped leader,
/// `Some(true)` for one that ended and is unreaped, `Some(false)` for one that runs.
#[derive(Debug)]
struct Answered {
    stopped: std::io::Result<super::GroupStopped>,
    sent: Vec<i32>,
    kills: usize,
    asks: usize,
    waits: Vec<usize>,
    tries: (usize, usize),
    left: Option<bool>,
}

/// For each leader-state query, `None` tells [`stopped_on_answers`] to use the answer of the
/// leader's own identity.
type Answer = Option<std::io::Result<super::Held>>;

/// `stopped_on_answers` runs one stop on a leader the case holds, with `answer` deciding each
/// leader-state query. `answer` gets the query's number, from 1, and its mode; `None` from it takes
/// the answer of the leader's own identity. The leader blocks in `read` on a pipe whose writer the
/// case holds. Where `planted.ended` is true the case kills it through its pin and holds it
/// unreaped. Each grace ends at its first check, so the stop asks in a fixed order: behind the
/// entry read, ahead of SIGTERM, behind the grace's one read, with a second grace ahead of its
/// SIGKILL and behind its one read, ahead of the closing SIGKILL, and then in the reap. The sender
/// records each request and returns `EPERM` for SIGTERM when `planted.refused` is true. `kill`
/// counts its calls and acts as `planted.kill` says. Behind a stop whose `kill` was
/// [`Kill::Sent`] and was called, the fixture waits for the leader's end through its pin. It
/// then reads `left` through the pin.
fn stopped_on_answers(
    planted: Planted,
    answer: &dyn Fn(usize, super::Asked) -> Answer,
) -> Answered {
    use std::os::fd::AsFd;
    let mut child = piped("read line");
    let (pid, own) = (child.id(), std::process::id());
    if planted.ended {
        let killed = child.pinned.signal(libc::SIGKILL);
        assert!(killed.expect("the pin signals"), "the case kills its child");
        assert_eq!(held_ended(pid), super::Held::Ended(-libc::SIGKILL));
    }
    let root = hiding("answers");
    let record = |fields: &[String]| {
        let at = root.0.join(pid.to_string());
        std::fs::create_dir(&at).expect("made");
        std::fs::write(at.join("stat"), stat_line("sh", fields)).expect("written");
    };
    let procfs = match planted.shows {
        Shows::Kernel => Path::new("/proc"),
        Shows::Hidden => &root.0,
        Shows::Released => {
            let mut fields = stat_fields("X", 0, 0, 0);
            fields[2] = "-1".to_owned();
            record(&fields);
            &root.0
        }
        Shows::OtherGroup => {
            record(&stat_fields("S", own, pid + 1, 1));
            &root.0
        }
    };
    let leader = identity(&child);
    let (mut sent, mut kills, mut asks, mut waits) = (Vec::new(), 0, 0, Vec::new());
    let mut send = |_: libc::pid_t, signal: i32| {
        sent.push(signal);
        if planted.refused && signal == libc::SIGTERM {
            return Err(refusal(libc::EPERM));
        }
        Ok(true)
    };
    let mut ask = |asked| {
        asks += 1;
        if asked == super::Asked::AtEnd {
            waits.push(asks);
        }
        answer(asks, asked).unwrap_or_else(|| leader.state(asked))
    };
    let mut kill = || {
        kills += 1;
        match planted.kill {
            Kill::Sent => leader.kill(),
            Kill::Refused(code) => Err(refusal(code)),
            Kill::Felled(code) => killed_then(&leader, pid, code),
        }
    };
    let ends = || true;
    let reap = planted.bounded.then_some(Duration::from_millis(50));
    let stop = super::GroupStop::new(WAIT, Some(&ends), reap, PAUSE);
    let stop = if planted.second {
        stop.with_second_grace()
    } else {
        stop
    };
    let (stopped, tries) =
        waits_of(|| super::stop_with(&mut child, &stop, procfs, &mut send, &mut ask, &mut kill));
    if matches!(planted.kill, Kill::Sent) && kills > 0 {
        let ended = readable(child.pinned.as_fd(), WAIT);
        assert!(ended, "the leader the fixture killed ends within {WAIT:?}");
    }
    let left = (!child.pinned.reaped()).then(|| child.pinned.ended());
    Answered {
        stopped,
        sent,
        kills,
        asks,
        waits,
        tries,
        left,
    }
}

const TERM_KILL: [i32; 2] = [libc::SIGTERM, libc::SIGKILL];

/// The stop runs on the handle of a child the case holds running, so each act by the id would reach
/// that child, while every leader-state query answers `Held::Gone`, as the identity of a leader
/// reaped outside the stop does: another child stands at the reaped leader's id. With the state
/// file missing, with a released task's record and with a record of another process group, the
/// stop requests zero signals, calls `kill` zero times and returns `ReapedElsewhere`, and the child
/// runs on unreaped. In each row's control the child's own identity answers and the same
/// arrangement records signal requests: SIGTERM and SIGKILL in the first two cases, and the
/// cleanup's SIGKILL in the third, whose record the stop refuses. The third control calls `kill`
/// once if the leader is running. Each row runs twice, on a leader that runs and on one that has
/// ended and is unreaped: the ended one stays unreaped behind the stop, and its control reaps it
/// with zero calls of `kill`.
#[test]
fn a_child_at_the_id_of_a_leader_reaped_elsewhere_gets_no_signal() {
    let gone = |_: usize, _: super::Asked| Some(Ok(super::Held::Gone));
    let own = |_: usize, _: super::Asked| None;
    for (shows, signals, kills) in [
        (Shows::Hidden, &TERM_KILL[..], 0),
        (Shows::Released, &TERM_KILL[..], 0),
        (Shows::OtherGroup, &[libc::SIGKILL][..], 1),
    ] {
        for ended in [false, true] {
            let planted = Planted {
                shows,
                ended,
                ..PLAIN
            };
            let spared = stopped_on_answers(planted, &gone);
            assert!(
                matches!(spared.stopped, Ok(super::GroupStopped::ReapedElsewhere)),
                "{planted:?}: {spared:?}"
            );
            assert_eq!(
                (
                    spared.sent.as_slice(),
                    spared.kills,
                    spared.asks,
                    spared.tries,
                    spared.left
                ),
                (&[][..], 0, 1, (0, 0), Some(ended)),
                "{planted:?}"
            );
            let control = stopped_on_answers(planted, &own);
            let then = if ended {
                (signals, 0, None)
            } else {
                (signals, kills, Some(false))
            };
            assert_eq!(
                (control.sent.as_slice(), control.kills, control.left),
                then,
                "{planted:?}: {control:?}"
            );
        }
    }
}

/// What the leader-state queries of one row answer; every other query takes the answer of the
/// leader's own identity.
#[derive(Clone, Copy, Debug)]
enum Says {
    /// `Held::Gone` from this query on.
    GoneFrom(usize),
    /// `Held::Ended(0)` from this query on.
    EndedFrom(usize),
    /// `Held::Running` at this query and `Held::Gone` from the next one on.
    RunningThenGone(usize),
}

impl Says {
    fn answer(self, query: usize) -> Answer {
        match self {
            Self::GoneFrom(from) | Self::RunningThenGone(from) if query > from => {
                Some(Ok(super::Held::Gone))
            }
            Self::GoneFrom(from) if query == from => Some(Ok(super::Held::Gone)),
            Self::RunningThenGone(from) if query == from => Some(Ok(super::Held::Running)),
            Self::EndedFrom(from) if query >= from => Some(Ok(super::Held::Ended(0))),
            _ => None,
        }
    }
}

/// The leader's own identity answers up to a numbered query and the row's [`Says`] from it on, as
/// after a reap outside the stop between two of its acts. The stop requests zero further signals,
/// makes zero waits by the id and sends the leader zero further SIGKILLs: a leader that has ended
/// is still unreaped behind the stop. A row with `None` as its outcome returns `ReapedElsewhere`;
/// a row of the cleanup returns the refused SIGTERM's `EPERM`. The rows cover each grace's read,
/// the query ahead of each SIGKILL to the group, the reap with a bound, the first look of a reap
/// with no bound, the query behind `ESRCH` from the leader's own SIGKILL, the `Asked::AtEnd` wait,
/// which the stop asks as the one query listed in `waits`, a `try_wait` that finds the leader
/// running after `Held::Ended(0)` (the only row that waits through the handle), the cleanup's
/// first query for running and ended leaders, and the cleanup's two queries around its `kill`.
/// In the control of the row with an ended answer the stop requests the same signals and returns
/// `Running` at its reap's bound. In every other
/// row's control the leader's own identity answers throughout and the stop goes on: it requests
/// the further signals, calls `kill`, or reaps the ended leader.
#[test]
fn a_leader_reaped_between_two_acts_of_the_stop_gets_no_further_signal_and_no_wait() {
    use Says::{EndedFrom, GoneFrom, RunningThenGone};
    let own = |_: usize, _: super::Asked| None;
    let (term, both) = (&[libc::SIGTERM][..], &TERM_KILL[..]);
    let thrice = &[libc::SIGTERM, libc::SIGKILL, libc::SIGKILL][..];
    let (runs, unreaped, eperm) = (Some(false), Some(true), Some(Some(libc::EPERM)));
    let wait: &[usize] = &[6];
    let over = Planted {
        ended: true,
        ..PLAIN
    };
    let twice = Planted {
        second: true,
        ..PLAIN
    };
    let endless = Planted {
        bounded: false,
        ..over
    };
    let unfound = Planted {
        kill: Kill::Refused(libc::ESRCH),
        ..endless
    };
    let killing = Planted {
        bounded: false,
        kill: Kill::Sent,
        ..PLAIN
    };
    let refused = Planted {
        refused: true,
        ..PLAIN
    };
    let spent = Planted {
        refused: true,
        ..over
    };
    #[rustfmt::skip]
    let rows = [
        ("the grace", PLAIN, GoneFrom(3), None, (term, 0, 3, &[][..], runs), (both, 0, runs)),
        ("the grace, ended", over, GoneFrom(3), None, (term, 0, 3, &[][..], unreaped), (both, 0, None)),
        ("ahead of SIGKILL", PLAIN, GoneFrom(4), None, (term, 0, 4, &[][..], runs), (both, 0, runs)),
        ("ahead of SIGKILL, ended", over, GoneFrom(4), None, (term, 0, 4, &[][..], unreaped), (both, 0, None)),
        ("the reap", over, GoneFrom(5), None, (both, 0, 5, &[][..], unreaped), (both, 0, None)),
        ("ahead of the second grace", twice, GoneFrom(4), None, (term, 0, 4, &[][..], runs), (thrice, 0, runs)),
        ("the second grace", twice, GoneFrom(5), None, (both, 0, 5, &[][..], runs), (thrice, 0, runs)),
        ("behind the second grace", twice, GoneFrom(6), None, (both, 0, 6, &[][..], runs), (thrice, 0, runs)),
        ("the first look", endless, GoneFrom(5), None, (both, 0, 5, &[][..], unreaped), (both, 0, None)),
        ("behind ESRCH", unfound, RunningThenGone(5), None, (both, 1, 6, &[][..], unreaped), (both, 0, None)),
        ("the wait with no bound", killing, GoneFrom(6), None, (both, 1, 6, wait, unreaped), (both, 1, None)),
        ("an ended answer", PLAIN, EndedFrom(5), None, (both, 0, 5, &[][..], runs), (both, 0, runs)),
        ("the cleanup", refused, GoneFrom(3), eperm, (term, 0, 3, &[][..], runs), (both, 1, runs)),
        ("the cleanup, ended", spent, GoneFrom(3), eperm, (term, 0, 3, &[][..], unreaped), (both, 0, None)),
        ("ahead of its kill", refused, GoneFrom(4), eperm, (both, 0, 4, &[][..], runs), (both, 1, runs)),
        ("ahead of its kill, ended", spent, GoneFrom(4), eperm, (both, 0, 4, &[][..], unreaped), (both, 0, None)),
        ("behind its kill", spent, RunningThenGone(4), eperm, (both, 1, 5, &[][..], unreaped), (both, 0, None)),
    ];
    for (name, planted, says, outcome, acts, then) in rows {
        let reaped = stopped_on_answers(planted, &|query, _| says.answer(query));
        let code = match &reaped.stopped {
            Ok(super::GroupStopped::ReapedElsewhere) => None,
            Err(error) => Some(error.raw_os_error()),
            Ok(other) => panic!("{name}: {other:?}"),
        };
        assert_eq!(code, outcome, "{name}: {reaped:?}");
        let (sent, waits) = (reaped.sent.as_slice(), reaped.waits.as_slice());
        assert_eq!(
            (sent, reaped.kills, reaped.asks, waits, reaped.left),
            acts,
            "{name}"
        );
        let tries = usize::from(matches!(says, EndedFrom(_)));
        assert_eq!(reaped.tries, (tries, 0), "{name}: waits through the handle");
        let control = stopped_on_answers(planted, &own);
        assert_eq!(
            (control.sent.as_slice(), control.kills, control.left),
            then,
            "{name}: {control:?}"
        );
    }
}

/// Leader-state query `at` fails with `EIO`, and the leader's own identity answers every other
/// query. The stop makes exactly `at` queries, and behind the failed one it requests zero signals,
/// calls `kill` zero times and makes zero waits. The error is the query's own `EIO`, and in the
/// cleanup row the stop preserves the `EPERM` that triggered cleanup.
///
/// In each control but one the corresponding query succeeds: the stop requests the remaining
/// signals, reaps the ended leader, or requests SIGKILL during cleanup and calls `kill`. In the
/// control of the row behind `ESRCH` the leader's own SIGKILL returns `EPERM`: the cleanup requests
/// SIGKILL and calls `kill`.
#[test]
fn a_failed_question_ends_the_stop_with_its_error_and_no_further_act() {
    let own = |_: usize, _: super::Asked| None;
    let (runs, unreaped) = (Some(false), Some(true));
    let (none, term, both) = (&[][..], &[libc::SIGTERM][..], &TERM_KILL[..]);
    let thrice = &[libc::SIGTERM, libc::SIGKILL, libc::SIGKILL][..];
    let (eio, eperm) = (libc::EIO, libc::EPERM);
    let ended = Planted {
        ended: true,
        ..PLAIN
    };
    let twice = Planted {
        second: true,
        ..PLAIN
    };
    let denied = Planted {
        bounded: false,
        ..PLAIN
    };
    let unfound = Planted {
        kill: Kill::Refused(libc::ESRCH),
        ..denied
    };
    let killing = Planted {
        kill: Kill::Sent,
        ..denied
    };
    let refused = Planted {
        refused: true,
        ..PLAIN
    };
    let spent = Planted {
        refused: true,
        ..ended
    };
    #[rustfmt::skip]
    let rows = [
        ("the entry read", PLAIN, 1, eio, (none, 0, runs), PLAIN, (both, 0, runs)),
        ("ahead of SIGTERM", PLAIN, 2, eio, (none, 0, runs), PLAIN, (both, 0, runs)),
        ("the grace", PLAIN, 3, eio, (term, 0, runs), PLAIN, (both, 0, runs)),
        ("ahead of SIGKILL", PLAIN, 4, eio, (term, 0, runs), PLAIN, (both, 0, runs)),
        ("the reap", ended, 5, eio, (both, 0, unreaped), ended, (both, 0, None)),
        ("ahead of the second grace", twice, 4, eio, (term, 0, runs), twice, (thrice, 0, runs)),
        ("the second grace", twice, 5, eio, (both, 0, runs), twice, (thrice, 0, runs)),
        ("behind ESRCH", unfound, 6, eio, (both, 1, runs), denied, (thrice, 2, runs)),
        ("the wait with no bound", killing, 6, eio, (both, 1, unreaped), killing, (both, 1, None)),
        ("the cleanup", refused, 3, eperm, (term, 0, runs), refused, (both, 1, runs)),
        ("the cleanup, ended", spent, 3, eperm, (term, 0, unreaped), spent, (both, 0, None)),
    ];
    for (name, planted, at, code, acts, control, then) in rows {
        let failing = |query: usize, _: super::Asked| (query == at).then(|| Err(refusal(eio)));
        let failed = stopped_on_answers(planted, &failing);
        let error = failed.stopped.as_ref().expect_err(name);
        assert_eq!(error.raw_os_error(), Some(code), "{name}: {failed:?}");
        assert_eq!(
            (failed.asks, failed.tries),
            (at, (0, 0)),
            "{name}: zero queries and zero waits behind the failed one"
        );
        assert_eq!(
            (failed.sent.as_slice(), failed.kills, failed.left),
            acts,
            "{name}"
        );
        let went_on = stopped_on_answers(control, &own);
        assert_eq!(
            (went_on.sent.as_slice(), went_on.kills, went_on.left),
            then,
            "{name}: {went_on:?}"
        );
    }
}

/// `held_in_waitid` polls the thread `tid` of this process until the kernel shows it blocked in
/// `waitid`: `/proc/self/task/<tid>/syscall` then opens with that call's number. Where that file
/// cannot be read, the state `S` of the thread's stat record counts as blocked.
///
/// # Errors
///
/// `answered` holds a message ahead of the block, or [`WAIT`] passes.
fn held_in_waitid<T>(
    tid: libc::pid_t,
    answered: &std::sync::mpsc::Receiver<T>,
) -> Result<(), String> {
    let (start, call) = (Instant::now(), format!("/proc/self/task/{tid}/syscall"));
    loop {
        if answered.try_recv().is_ok() {
            return Err(format!("the thread {tid} answered ahead of its block"));
        }
        let blocked = match std::fs::read_to_string(&call) {
            Ok(shown) => {
                let number = shown.split_whitespace().next();
                number.and_then(|number| number.parse().ok()) == Some(libc::SYS_waitid)
            }
            Err(_) => {
                let record = Stat::read(tid).ok().flatten();
                record.is_some_and(|record| record.state == b'S')
            }
        };
        if blocked {
            return Ok(());
        }
        if start.elapsed() >= WAIT {
            return Err(format!("the thread {tid} is not blocked {WAIT:?} on"));
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// The identity's descriptor is close-on-exec. `Asked::AtEnd` adds no option to the question and
/// `Asked::Now` adds `WNOHANG`. A question with `Asked::AtEnd` answers with the child's end once
/// the identity's SIGKILL ended it. The case sends that SIGKILL once [`held_in_waitid`] reads the
/// asking thread as blocked with no answer sent; an answer ahead of the SIGKILL fails the case.
/// The close
/// of the child's pipe where the answer is missing after [`WAIT`] is the case's watchdog.
/// A second question finds the same end, since a question leaves the status with the child's
/// waiter. An ended child held unreaped takes a further SIGKILL. After `child.wait()` reaps the
/// child, both questions answer `Held::Gone` and the SIGKILL returns `ESRCH`.
///
/// PID 1, the caller's PID and the id of a thread of this process that leads no thread group all
/// identify nonchildren and give the empty identity: it holds no descriptor, both state queries
/// return `Held::Gone`, and `kill` returns `ESRCH`. `Identity::of` also returns the empty identity
/// for the PID of a leader the case reaped while a second member keeps its process group.
#[test]
fn the_identity_of_a_held_child_answers_for_that_child_and_signals_it() {
    use super::{Asked, Held as Kernel, Identity};
    use std::os::fd::AsRawFd;
    assert_eq!((Asked::Now.wait(), Asked::AtEnd.wait()), (libc::WNOHANG, 0));
    let open = &mut super::pidfd;
    let mut child = piped("read line");
    let leader = Identity::of(child.id(), open).expect("the identity of a running child opens");
    let descriptor = leader.0.as_ref().map(AsRawFd::as_raw_fd);
    let descriptor = descriptor.expect("the identity of a held child keeps its descriptor");
    // SAFETY: `fcntl` with `F_GETFD` takes two integers and touches no memory of the caller.
    let flags = unsafe { libc::fcntl(descriptor, libc::F_GETFD) };
    assert!(flags >= 0 && flags & libc::FD_CLOEXEC != 0, "{flags}");
    assert_eq!(leader.state(Asked::Now).ok(), Some(Kernel::Running));
    let killed = Kernel::Ended(-libc::SIGKILL);
    let ended = std::thread::scope(|scope| {
        let (answer, answered) = std::sync::mpsc::channel();
        let (asker, asking) = std::sync::mpsc::channel();
        let leader = &leader;
        scope.spawn(move || {
            // SAFETY: `gettid` takes no argument and cannot fail.
            let _ = asker.send(unsafe { libc::gettid() });
            answer.send(leader.state(Asked::AtEnd).ok())
        });
        let asker = asking.recv().expect("the asking thread sends its id");
        let waits = held_in_waitid(asker, &answered);
        let sent = leader.kill();
        let late = answered.recv_timeout(WAIT).ok();
        if late.is_none() {
            drop(child.stdin.take());
        }
        (waits, sent.ok(), late)
    });
    assert_eq!(ended, (Ok(()), Some(()), Some(Some(killed))));
    assert_eq!(leader.state(Asked::Now).ok(), Some(killed));
    assert!(
        !child.pinned.reaped(),
        "two questions left the child unreaped"
    );
    leader
        .kill()
        .expect("an ended child held unreaped takes SIGKILL");
    let status = child.wait().expect("the case reaps its child");
    assert_eq!(status.signal(), Some(libc::SIGKILL));
    let vacant = |identity: &Identity| {
        let code = identity.kill().map_err(|error| error.raw_os_error());
        let states = [Asked::Now, Asked::AtEnd].map(|asked| identity.state(asked).ok());
        (states, code)
    };
    let gone = ([Some(Kernel::Gone); 2], Err(Some(libc::ESRCH)));
    assert_eq!(vacant(&leader), gone, "behind the case's wait");
    let (tid, parked) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let thread = std::thread::spawn(move || {
        // SAFETY: `gettid` takes no argument and cannot fail.
        let _ = tid.send(unsafe { libc::gettid() });
        let _ = released.recv();
    });
    let tid = parked.recv().expect("the thread sends its id");
    let tid = u32::try_from(tid).expect("a thread id is positive");
    for (name, id) in [
        ("pid 1", 1),
        ("this process", std::process::id()),
        ("a thread of this process", tid),
    ] {
        let identity = Identity::of(id, open).expect(name);
        assert!(identity.0.is_none(), "{name}: the empty identity");
        assert_eq!(vacant(&identity), gone, "{name}");
    }
    drop(release);
    thread.join().expect("the parked thread ends");
    for code in [libc::ESRCH, libc::EINVAL, libc::ENOENT] {
        let identity = Identity::of(1, &mut |_| Err(refusal(code))).expect("no child at pid 1");
        assert!(identity.0.is_none(), "{code}: the empty identity");
    }
    assert!(
        super::held(0).is_err(),
        "the kernel refuses a wait on the id 0"
    );
    let unasked = Identity::of(0, &mut |_| Err(refusal(libc::ESRCH)));
    assert!(
        matches!(unasked, Err(super::Unheld::Refused(_))),
        "a failed wait by the id confirms no absence"
    );
    let child = Held::new(group_leader("exit 0"));
    let second = beside(&child);
    reap_outside(&child.pinned);
    let identity = Identity::of(child.id(), open).expect("an id that a process group keeps");
    assert!(
        identity.0.is_none(),
        "a reaped leader gives the empty identity"
    );
    assert!(spared(second), "the second child of the leader's group");
}

#[test]
fn a_forked_child_sends_its_own_process_descriptor_to_its_parent() {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::process::CommandExt;

    let pair = || {
        let mut ends = [-1; 2];
        let kind = libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
        // SAFETY: `socketpair` writes two descriptors into `ends`, which outlives the call.
        let made = unsafe { libc::socketpair(libc::AF_UNIX, kind, 0, ends.as_mut_ptr()) };
        assert_eq!(made, 0, "a socket pair opens");
        // SAFETY: `socketpair` returned two open descriptors, and each `OwnedFd` takes sole
        // ownership of one.
        unsafe { (OwnedFd::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) }
    };
    let reporting = |sender: &OwnedFd| {
        let sender = sender.as_raw_fd();
        let mut command = Command::new("sleep");
        command.arg("600");
        // SAFETY: `sent_own` must use only async-signal-safe operations between `fork` and
        // `execve`.
        unsafe { command.pre_exec(move || super::sent_own(sender)) };
        command.spawn()
    };
    let (report, reported) = pair();
    assert!(
        super::received(&report).is_none(),
        "an empty queue holds no descriptor"
    );
    let mut child = reporting(&reported).expect("the child starts behind its report");
    let first = super::received(&report).expect("the report holds a descriptor");
    let again = super::received(&report).expect("the report stays queued");
    for descriptor in [&first, &again] {
        // SAFETY: `fcntl` with `F_GETFD` takes two integers and touches no memory of the caller.
        let flags = unsafe { libc::fcntl(descriptor.as_raw_fd(), libc::F_GETFD) };
        assert!(flags >= 0 && flags & libc::FD_CLOEXEC != 0, "{flags}");
    }
    let sent = super::killed_through(&again);
    if sent.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().expect("the case reaps its child");
    sent.expect("the descriptor names a process");
    assert_eq!(
        status.signal(),
        Some(libc::SIGKILL),
        "the descriptor names the child that sent it"
    );
    let reaped = super::killed_through(&first).map_err(|error| error.raw_os_error());
    assert_eq!(reaped, Err(Some(libc::ESRCH)), "behind the child's reap");
    let (report, reported) = pair();
    // SAFETY: `report` keeps the socket descriptor open throughout the `shutdown` call.
    let shut = unsafe { libc::shutdown(report.as_raw_fd(), libc::SHUT_RDWR) };
    assert_eq!(shut, 0, "the receiving socket shuts down");
    drop(report);
    match reporting(&reported) {
        Err(refused) => assert_eq!(refused.raw_os_error(), Some(libc::EPIPE), "{refused}"),
        Ok(mut started) => {
            let _ = started.kill();
            let _ = started.wait();
            panic!("a child started behind a report to a closed peer");
        }
    }
    let (report, reported) = pair();
    let byte = [0_u8];
    // SAFETY: `send` reads one byte of `byte`, which outlives the call.
    let sent = unsafe { libc::send(reported.as_raw_fd(), byte.as_ptr().cast(), 1, 0) };
    assert_eq!(sent, 1, "the byte is sent");
    assert!(
        super::received(&report).is_none(),
        "a message of one byte holds no descriptor"
    );
}

/// When leader identification fails, the stop error preserves the cause's kind and names the
/// leader, the call, and the cause. It names the Linux 5.4 minimum only for errors indicating
/// missing pidfd support: `ENOSYS` from `pidfd_open` or `EINVAL` from `waitid` on the leader's
/// descriptor.
#[test]
fn the_error_of_a_failed_identity_names_the_leader_and_the_kernel_the_stop_needs() {
    let open = "pidfd_open";
    let wait = "waitid on the leader's descriptor";
    let floor = "; the stop needs Linux 5.4 or later";
    for (call, lacking, code, named) in [
        (open, libc::ENOSYS, libc::EMFILE, ""),
        (open, libc::ENOSYS, libc::ENOSYS, floor),
        (wait, libc::EINVAL, libc::EBADF, ""),
        (wait, libc::EINVAL, libc::EINVAL, floor),
    ] {
        let cause = refusal(code);
        let error = super::unstopped(7, call, lacking, &cause);
        let words = format!("the group of the leader 7 was not stopped: {call}: {cause}{named}");
        assert_eq!((error.kind(), error.to_string()), (cause.kind(), words));
    }
    let cause = refusal(libc::ENFILE);
    for (cleaned, did) in [
        (
            super::Cleaned::Requested,
            "so the stop requested SIGKILL for its group by its id",
        ),
        (
            super::Cleaned::Gone,
            "and its id names no child of this process, so the stop sent no signal",
        ),
    ] {
        let error = super::unheld(7, cleaned, &cause);
        let words = format!(
            "the leader 7 could not be held by a process descriptor, {did}: pidfd_open: {cause}"
        );
        assert_eq!((error.kind(), error.to_string()), (cause.kind(), words));
    }
}

/// `stop_by_id` uses the supplied answer to decide whether to signal the group. With a handle that
/// holds its child's status and an answer of running, as where another child of the process holds
/// the id, it requests SIGKILL for the group and calls `kill` zero times: `try_wait` returns the
/// stored status. With an answer of gone for a child that runs, it requests zero signals and its
/// error says that the id names no child. A failed answer requests zero signals too, and
/// its error says that the child was not read. In the control
/// the handle's child still runs. `stop_by_id` calls `kill` once and reaps the child after SIGKILL
/// terminates it. With no bound on the reap, the sender records the group's SIGKILL and sends
/// nothing, so the leader runs until `kill`, and the stop returns with the leader reaped. Where
/// `kill` ends the leader and then returns `ESRCH`, the stop leaves the ended leader unreaped;
/// where it returns `EACCES`, the stop polls once more and reaps the leader. Each requested
/// signal is SIGKILL for the group of the leader's id.
///
/// Each row states the polls and the blocking waits through the handle that the stop makes: one
/// poll behind a stored status, zero behind an answer of gone, one poll and one blocking wait
/// with no bound on the reap, two or more polls where the stop waits for the leader's end under
/// its bound, one poll in total when `kill` returns `ESRCH`, and two in total when it returns
/// `EACCES`.
#[test]
fn a_stop_by_the_id_sends_its_leader_nothing_where_the_handle_holds_a_status() {
    let (bound, cause) = (Some(WAIT), refusal(libc::EMFILE));
    let requested = "so the stop requested SIGKILL for its group by its id";
    let unnamed = "and its id names no child of this process, so the stop sent no signal";
    let unread = "and waitid gave no answer for its id, so the stop sent no signal";
    let (running, gone) = (super::Held::Running, super::Held::Gone);
    let (polled, unreaped) = (2..=usize::MAX, Some(true));
    #[rustfmt::skip]
    let rows = [
        ("a stored status", true, Ok(running), bound, None, requested, 0, (1..=1, 0), None),
        ("a gone answer", false, Ok(gone), bound, None, unnamed, 0, (0..=0, 0), Some(false)),
        ("a failed answer", false, Err(refusal(libc::EIO)), bound, None, unread, 0, (0..=0, 0), Some(false)),
        ("the control", false, Ok(running), bound, None, requested, 1, (polled, 0), None),
        ("no bound", false, Ok(running), None, None, requested, 1, (1..=1, 1), None),
        ("a kill that returns ESRCH", false, Ok(running), bound, Some(libc::ESRCH), requested, 1, (1..=1, 0), unreaped),
        ("a kill that returns EACCES", false, Ok(running), bound, Some(libc::EACCES), requested, 1, (2..=2, 0), None),
    ];
    for (name, reaped, answer, reap, felled, did, kills, waits, left) in rows {
        let stop = super::GroupStop::new(WAIT, None, reap, PAUSE);
        let mut child = piped("read line");
        let (pid, group) = (child.id(), pid_of(&child));
        if reaped {
            let killed = child.pinned.signal(libc::SIGKILL);
            assert!(killed.expect("the pin signals"), "the case kills its child");
            child
                .wait()
                .expect("the case reaps its child through the handle");
        }
        let (mut sent, mut killed) = (Vec::new(), 0);
        let mut send = |group: libc::pid_t, signal: i32| {
            sent.push((group, signal));
            Ok(true)
        };
        let mut kill = |child: &mut std::process::Child| {
            killed += 1;
            child.kill()?;
            let Some(code) = felled else {
                return Ok(());
            };
            assert_eq!(held_ended(child.id()), super::Held::Ended(-libc::SIGKILL));
            Err(refusal(code))
        };
        let stopped =
            waits_of(|| super::stop_by_id(&mut child, &stop, &cause, answer, &mut send, &mut kill));
        let (error, (polls, blocking)) = stopped;
        let words = format!(
            "the leader {pid} could not be held by a process descriptor, {did}: pidfd_open: {cause}"
        );
        assert_eq!(error.to_string(), words, "{name}");
        let requests: &[(libc::pid_t, i32)] = if did == requested {
            &[(group, libc::SIGKILL)]
        } else {
            &[]
        };
        assert_eq!((sent.as_slice(), killed), (requests, kills), "{name}");
        assert!(
            waits.0.contains(&polls) && waits.1 == blocking,
            "{name}: {polls} polls and {blocking} blocking waits"
        );
        let behind = (!child.pinned.reaped()).then(|| child.pinned.ended());
        assert_eq!(behind, left, "{name}: the leader behind the stop");
        if kills == 1 {
            let status = child.try_wait().expect("the handle holds the status");
            let ended = status.and_then(|status| status.signal());
            assert_eq!(ended, Some(libc::SIGKILL), "{name}");
        }
    }
}

/// `pidfd_open` fails with `EMFILE`, `ENFILE` or `ENOMEM`. The stop sends SIGKILL to the group by
/// ID, reaps the leader, and returns an error of the open's kind. The error identifies the leader,
/// the `pidfd_open` failure, and the group SIGKILL. The leader ignores SIGTERM and a second group
/// member has the default SIGTERM disposition: both end by SIGKILL, and the leader's handle holds
/// its status. For a child in the caller's process group, the stop's SIGKILL through the handle
/// terminates the child, and the stop reaps it within five seconds. With a grace past the clock's
/// range the stop kills and reaps the same way and returns `InvalidInput`.
#[test]
fn a_stop_whose_open_finds_no_descriptor_or_memory_kills_the_group_by_the_id() {
    use std::os::fd::AsFd;
    let killed = Some(libc::SIGKILL);
    let bound = Some(Duration::from_secs(5));
    for (grace, kind) in [
        (WAIT, refusal(libc::EMFILE).kind()),
        (Duration::MAX, std::io::ErrorKind::InvalidInput),
    ] {
        let brief = super::GroupStop::new(grace, None, bound, PAUSE);
        let member = Command::new("sh")
            .args(["-c", "read line"])
            .stdin(std::process::Stdio::piped())
            .spawn();
        let mut member = Held::new(member.expect("a child in this process's group starts"));
        let unled = super::stop_opened(&mut member, &brief, &mut |_| Err(refusal(libc::EMFILE)));
        assert!(
            matches!(unled, Err(super::Unstopped::Failed(_))),
            "{grace:?}"
        );
        let unled = unled.map_err(std::io::Error::from);
        assert_eq!(unled.map_err(|error| error.kind()), Err(kind), "{grace:?}");
        assert!(
            member.pinned.reaped(),
            "{grace:?}: the stop reaped the child"
        );
        let status = member.try_wait().expect("the handle holds the status");
        assert_eq!(
            status.and_then(|status| status.signal()),
            killed,
            "{grace:?}"
        );
    }
    let stop = super::GroupStop::new(WAIT, None, Some(WAIT), PAUSE);
    for code in [libc::EMFILE, libc::ENFILE, libc::ENOMEM] {
        let mut child = held_ignoring_term();
        let mut second = beside(&child);
        let pid = child.id();
        let stopped = super::stop_opened(&mut child, &stop, &mut |_| Err(refusal(code)));
        assert!(
            matches!(stopped, Err(super::Unstopped::Failed(_))),
            "{code}"
        );
        let stopped = stopped.map_err(std::io::Error::from);
        let cause = refusal(code);
        let words = format!(
            "the leader {pid} could not be held by a process descriptor, so the stop requested SIGKILL \
             for its group by its id: pidfd_open: {cause}"
        );
        let error = stopped.expect_err("the open's error is the stop's");
        assert_eq!(
            (error.kind(), error.to_string()),
            (cause.kind(), words),
            "{code}"
        );
        assert!(child.pinned.reaped(), "{code}: the stop reaped the leader");
        let status = child.try_wait().expect("the handle holds the status");
        assert_eq!(status.and_then(|status| status.signal()), killed, "{code}");
        let ended = readable(second.child.pinned.as_fd(), WAIT);
        assert!(ended, "{code}: the second member of the group ends");
        let status = second.child.wait().expect("the case reaps the member");
        assert_eq!(status.signal(), killed, "{code}: the member");
    }
}

/// `pidfd_open` can fail with `ENOSYS` or `EPERM`, or report `ESRCH`, `EINVAL` or `ENOENT` for a
/// leader that remains a running child of the caller. The initial `waitid` call fails with `EBADF`
/// on a `/dev/null` descriptor. In each case the stop error preserves the cause's kind and
/// identifies the leader and failed call. Only `ENOSYS` adds the Linux 5.4 minimum. The leader has
/// the default SIGTERM disposition and blocks in `read` on a pipe the test holds: the leader
/// remains alive and unreaped after the refusal. Closing the pipe lets the leader return an exit
/// code, confirming that the leader survived the stop. A leader that SIGKILL ended ahead of the
/// stop remains unreaped when `pidfd_open` fails with `EPERM` or `waitid` fails with `EBADF`. With
/// `open` returning the descriptor of this process, the first `waitid` call returns `ECHILD`: the
/// stop returns `GroupStopped::ReapedElsewhere` and leaves a running leader running and an ended
/// one unreaped.
#[test]
fn a_stop_whose_open_is_refused_ends_before_any_signal() {
    use std::os::fd::{AsFd, OwnedFd};
    let stop = super::GroupStop::new(WAIT, None, Some(WAIT), PAUSE);
    let open = "pidfd_open";
    let floor = "; the stop needs Linux 5.4 or later";
    let asked = "waitid on the leader's descriptor";
    let ending = |ends: bool| {
        let child = ending_at_term();
        if ends {
            let killed = child.pinned.signal(libc::SIGKILL);
            assert!(killed.expect("the pin signals"), "the case kills its child");
            assert!(readable(child.pinned.as_fd(), WAIT), "the child ends");
        }
        child
    };
    for ends in [false, true] {
        let mut child = ending(ends);
        let own = &mut |_| super::pidfd(std::process::id());
        let stopped = super::stop_opened(&mut child, &stop, own);
        let elsewhere = matches!(stopped, Ok(super::GroupStopped::ReapedElsewhere));
        assert!(elsewhere, "{ends}: {stopped:?}");
        let left = (!child.pinned.reaped()).then(|| child.pinned.ended());
        assert_eq!(left, Some(ends), "{ends}: the leader is as it was");
    }
    for (call, code, named, ends) in [
        (open, Some(libc::ENOSYS), floor, false),
        (open, Some(libc::EPERM), "", false),
        (open, Some(libc::EPERM), "", true),
        (open, Some(libc::ESRCH), "", false),
        (open, Some(libc::EINVAL), "", false),
        (open, Some(libc::ENOENT), "", false),
        (asked, None, "", false),
        (asked, None, "", true),
    ] {
        let mut child = ending(ends);
        let pid = child.id();
        let mut opened = |_: u32| match code {
            Some(code) => Err(refusal(code)),
            None => Ok(OwnedFd::from(std::fs::File::open("/dev/null")?)),
        };
        let stopped = super::stop_opened(&mut child, &stop, &mut opened);
        assert!(
            matches!(stopped, Err(super::Unstopped::Refused(_))),
            "{code:?}"
        );
        let stopped = stopped.map_err(std::io::Error::from);
        let cause = refusal(code.unwrap_or(libc::EBADF));
        let words =
            format!("the group of the leader {pid} was not stopped: {call}: {cause}{named}");
        let error = stopped.expect_err("the refusal is the stop's error");
        assert_eq!(
            (error.kind(), error.to_string()),
            (cause.kind(), words),
            "{code:?}"
        );
        let left = (!child.pinned.reaped()).then(|| child.pinned.ended());
        assert_eq!(
            left,
            Some(ends),
            "{code:?}: the leader is as it was, unreaped"
        );
        drop(child.stdin.take());
        let ended = readable(child.pinned.as_fd(), WAIT);
        assert!(ended, "{code:?}: the leader ends at its pipe's close");
        let status = child.wait().expect("the case reaps its child");
        assert_eq!(status.code().is_some(), !ends, "{code:?}: {status:?}");
    }
}

/// `at` keeps the failed call's error code beside an error of the call's kind whose text is the
/// path and the call's error. `lacked_descriptor` holds for `EMFILE` and `ENFILE` alone. The read
/// of a directory in the record's place keeps `EISDIR`; a record that `parsed` refuses and a view
/// that shows another id carry no code.
#[test]
fn a_read_that_found_no_descriptor_is_told_by_its_error_code() {
    let path = Path::new("/proc/7/stat");
    for (code, lacks) in [
        (libc::EMFILE, true),
        (libc::ENFILE, true),
        (libc::ENOMEM, false),
        (libc::EIO, false),
        (libc::EACCES, false),
    ] {
        let cause = refusal(code);
        let told = super::at(path, &cause);
        assert_eq!(
            (told.error.kind(), told.error.to_string()),
            (cause.kind(), format!("/proc/7/stat: {cause}")),
            "{code}"
        );
        assert_eq!(
            (told.code, told.lacked_descriptor()),
            (Some(code), lacks),
            "{code}"
        );
    }
    let (root, own) = (hiding("unread-record"), std::process::id());
    std::fs::create_dir_all(root.0.join("7/stat")).expect("made");
    let unread = super::record(&root.0, 7, own).expect_err("a directory");
    assert_eq!(unread.code, Some(libc::EISDIR), "{}", unread.error);
    std::fs::create_dir(root.0.join("8")).expect("made");
    let elsewhere = stat_line("sh", &stat_fields("S", own, 7, 1));
    std::fs::write(root.0.join("8/stat"), elsewhere).expect("written");
    let refused = super::record(&root.0, 8, own).expect_err("a record of another group");
    assert_eq!((refused.code, refused.lacked_descriptor()), (None, false));
    let foreign = super::viewed(&root.0, own + 1).expect_err("a view of another id");
    assert_eq!((foreign.code, foreign.lacked_descriptor()), (None, false));
}

/// A failed read of the procfs view keeps the failed call's kind, and so does a failed read of the
/// leader's record other than `ENOENT` or `ESRCH`: the error's text is the file's path, a colon
/// and the call's own words. A view of another id and a record of another group produce
/// `InvalidData` messages that include the file's path. `own_view` returns the view's error,
/// `leader_under` returns the view's or the record's, and a stop on the same root returns the same
/// kind and text behind its cleanup: the sender records SIGKILL for the group and the leader's pin
/// reads reaped.
#[test]
fn an_error_of_a_read_names_its_file_and_keeps_the_kind_of_the_failed_call() {
    let own = std::process::id();
    let stop = super::GroupStop::new(WAIT, None, Some(WAIT), PAUSE);
    let failed = |path: &Path, code: i32| {
        let cause = refusal(code);
        (cause.kind(), format!("{}: {cause}", path.display()))
    };
    let refused = |text: String| (std::io::ErrorKind::InvalidData, text);
    let shown = |error: std::io::Error| (error.kind(), error.to_string());
    #[derive(Clone, Copy, Debug)]
    enum Row {
        NoView,
        ViewIsADirectory,
        ViewOfAnotherId,
        RecordIsADirectory,
        RecordOfAnotherGroup,
    }
    for row in [
        Row::NoView,
        Row::ViewIsADirectory,
        Row::ViewOfAnotherId,
        Row::RecordIsADirectory,
        Row::RecordOfAnotherGroup,
    ] {
        let name = format!("{row:?}");
        let scratch = crate::paths::tests::Scratch::new("read-errors");
        let root = &scratch.0;
        let mut child = piped("read line");
        let pid = child.id();
        let (status, stat) = (root.join("self/status"), root.join(format!("{pid}/stat")));
        std::fs::create_dir(root.join("self")).expect("made");
        std::fs::create_dir(root.join(pid.to_string())).expect("made");
        let view = |id: u32| std::fs::write(&status, format!("NStgid:\t{id}\n")).expect("written");
        let (told, unviewed) = match row {
            Row::NoView => (failed(&status, libc::ENOENT), true),
            Row::ViewIsADirectory => {
                std::fs::create_dir(&status).expect("made");
                let words = format!("{}: it is no regular file", status.display());
                (refused(words), true)
            }
            Row::ViewOfAnotherId => {
                view(own + 1);
                let words = format!(
                    "{} holds no NStgid line of the one id {own}, so /proc shows another PID namespace",
                    status.display()
                );
                (refused(words), true)
            }
            Row::RecordIsADirectory => {
                view(own);
                std::fs::create_dir(&stat).expect("made");
                (failed(&stat, libc::EISDIR), false)
            }
            Row::RecordOfAnotherGroup => {
                view(own);
                let record = stat_line("sh", &stat_fields("S", own, pid + 1, 1));
                std::fs::write(&stat, record).expect("written");
                let words = format!(
                    "{} names the process group {}, so the child leads no group of its own",
                    stat.display(),
                    pid + 1
                );
                (refused(words), false)
            }
        };
        let seen = super::own_view(root, own).map_err(shown);
        let view_s = if unviewed { Err(told.clone()) } else { Ok(()) };
        assert_eq!(seen, view_s, "{name}: the view");
        let read = super::leader_under(root, pid, own).map_err(shown);
        assert_eq!(read, Err(told.clone()), "{name}: the leader's state");
        let mut sent = Vec::new();
        let mut send = |_: libc::pid_t, signal: i32| {
            sent.push(signal);
            Ok(true)
        };
        let stopped = stop_under(&mut child, &stop, root, &mut send).map_err(shown);
        assert_eq!(stopped, Err(told), "{name}: the stop");
        assert_eq!(sent, [libc::SIGKILL], "{name}: the cleanup's signal");
        assert!(
            child.pinned.reaped(),
            "{name}: the cleanup reaps the leader"
        );
    }
}

const DESCRIPTORS_ROLE: &str = "KESTRIKE_PROCESS_DESCRIPTORS_ROLE";

/// `soft_descriptor_limit` sets this process's soft limit of open descriptors to `soft` and returns
/// the limit it replaced.
///
/// # Panics
///
/// `getrlimit` or `setrlimit` fails.
fn soft_descriptor_limit(soft: libc::rlim_t) -> libc::rlim_t {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `getrlimit` fills `limit`, a local that outlives the call.
    let read = unsafe { libc::getrlimit(libc::RLIMIT_NOFILE, &mut limit) };
    assert_eq!(read, 0, "the descriptor limit reads");
    let replaced = std::mem::replace(&mut limit.rlim_cur, soft);
    // SAFETY: `setrlimit` reads `limit`, a local that outlives the call.
    let set = unsafe { libc::setrlimit(libc::RLIMIT_NOFILE, &limit) };
    assert_eq!(set, 0, "the descriptor limit is set");
    replaced
}

/// `descriptors` counts the entries of `/proc/self/fd`, the open descriptors of this process,
/// including the descriptor that `read_dir` opens.
///
/// # Panics
///
/// `read_dir` returns an error or its iterator yields an error.
fn descriptors() -> usize {
    let listed = std::fs::read_dir("/proc/self/fd").expect("the descriptors list");
    let listed = listed.collect::<std::io::Result<Vec<_>>>();
    listed.expect("an entry of the descriptors' listing").len()
}

/// `descriptors_left` sets the soft limit to the lowest free descriptor number plus `free`. Open
/// descriptors in that range reduce the number of available slots.
fn descriptors_left(free: libc::rlim_t) {
    use std::os::fd::AsRawFd;
    let lowest = std::fs::File::open("/dev/null").expect("the null device opens");
    let number = libc::rlim_t::try_from(lowest.as_raw_fd()).expect("a descriptor's number");
    drop(lowest);
    soft_descriptor_limit(number + free);
}

/// A soft descriptor limit binds the whole process, so the role runs in a process of its own with
/// one test thread. With the limit at zero, a read of the leader's state returns the `EMFILE` of
/// the read of `/proc/self/status` with that file's path, and `pidfd_open` fails with `EMFILE`.
/// `stop_group` sends
/// SIGKILL to the group by ID, reaps the leader, which ignores SIGTERM, and returns the error of
/// `pidfd_open` with `EMFILE`'s kind; a second member of the leader's group ends by that SIGKILL.
/// With exactly one descriptor number free, the stop's leader
/// pidfd takes that slot, so the read of `/proc/self/status` ahead of each read of the state file
/// fails with `EMFILE`. `stop_group`
/// still sends SIGTERM first and returns `GroupStopped::Reaped` with a status reporting SIGTERM.
/// Under the same limit and a grace of 20 ms, a leader that ignores SIGTERM ends by SIGKILL.
/// With the limit set back, a stop reaps its leader, and the count of open descriptors at the
/// role's end equals the count at its start. With one descriptor number free again, a child that stays in this process's group
/// fails the `getpgid` check: the stop returns `InvalidData` and its cleanup reaps the child.
#[test]
fn a_stop_at_the_descriptor_limit_kills_its_group_by_the_id_or_stops_it_in_order() {
    use std::os::fd::AsFd;
    let name = "a_stop_at_the_descriptor_limit_kills_its_group_by_the_id_or_stops_it_in_order";
    if started_again(DESCRIPTORS_ROLE).is_some() {
        let stop = super::GroupStop::new(WAIT, None, Some(WAIT), PAUSE);
        let before = descriptors();
        let mut child = held_ignoring_term();
        let mut second = beside(&child);
        let pid = child.id();
        let open = soft_descriptor_limit(0);
        let unseen = super::leader(pid);
        let unheld = super::stop_group(&mut child, &stop);
        soft_descriptor_limit(open);
        let cause = refusal(libc::EMFILE);
        let words = format!(
            "the leader {pid} could not be held by a process descriptor, so the stop requested SIGKILL \
             for its group by its id: pidfd_open: {cause}"
        );
        let shown = |error: &std::io::Error| (error.kind(), error.to_string());
        let told = unheld.as_ref().err().map(shown);
        let unseen = unseen.as_ref().err().map(shown);
        let unseen = unseen == Some((cause.kind(), format!("/proc/self/status: {cause}")));
        let by_kill = |status: std::process::ExitStatus| status.signal() == Some(libc::SIGKILL);
        let killed = child.pinned.reaped()
            && matches!(child.try_wait(), Ok(Some(status)) if by_kill(status))
            && readable(second.child.pinned.as_fd(), WAIT)
            && matches!(second.child.wait(), Ok(status) if by_kill(status));
        drop((child, second));

        let mut child = ending_at_term();
        descriptors_left(1);
        let ordered = super::stop_group(&mut child, &stop);
        soft_descriptor_limit(open);
        let in_order = child.pinned.reaped()
            && matches!(ordered, Ok(super::GroupStopped::Reaped(status)) if status.signal() == Some(libc::SIGTERM));
        drop(child);

        let brief = super::GroupStop::new(PAUSE, None, Some(WAIT), PAUSE);
        let mut child = held_ignoring_term();
        descriptors_left(1);
        let closing = super::stop_group(&mut child, &brief);
        soft_descriptor_limit(open);
        let in_order = in_order
            && child.pinned.reaped()
            && matches!(closing, Ok(super::GroupStopped::Reaped(status)) if by_kill(status));
        drop(child);

        let mut control = ending_at_term();
        let stopped = super::stop_group(&mut control, &stop);
        let closed =
            control.pinned.reaped() && matches!(stopped, Ok(super::GroupStopped::Reaped(_)));
        drop(control);

        let member = Command::new("sh")
            .args(["-c", "read line"])
            .env_remove("TMOUT")
            .stdin(std::process::Stdio::piped())
            .spawn();
        let mut member = Held::new(member.expect("a child in this process's group starts"));
        descriptors_left(1);
        let grouped = super::stop_group(&mut member, &stop);
        soft_descriptor_limit(open);
        let refused = grouped.as_ref().err();
        let refused = refused.is_some_and(|error| {
            error.kind() == std::io::ErrorKind::InvalidData
                && error
                    .to_string()
                    .ends_with("so it leads no group of its own")
        });
        let unled = refused && member.pinned.reaped();
        drop(member);

        let member = Command::new("sh")
            .args(["-c", "read line"])
            .env_remove("TMOUT")
            .stdin(std::process::Stdio::piped())
            .spawn();
        let mut member = Held::new(member.expect("a child in this process's group starts"));
        descriptors_left(0);
        let (mut asks, mut acts) = (0, 0);
        let lost = super::stop_with(
            &mut member,
            &stop,
            Path::new("/proc"),
            &mut |_, _| {
                acts += 1;
                Ok(true)
            },
            &mut |_| {
                asks += 1;
                Ok(if asks == 1 {
                    super::Held::Running
                } else {
                    super::Held::Gone
                })
            },
            &mut || Err(refusal(libc::EPERM)),
        );
        soft_descriptor_limit(open);
        let lost = matches!(lost, Ok(super::GroupStopped::ReapedElsewhere)) && asks == 2;
        let unled = unled && lost && acts == 0 && !member.pinned.reaped();
        drop(member);
        let after = descriptors();
        let closed = closed && before == after;
        let held = told == Some((cause.kind(), words)) && killed && in_order && closed && unled;
        if !(held && unseen) {
            eprintln!(
                "at the limit {unheld:?}, killed and reaped: {killed}, the state's read as its \
                 caller sees it: {unseen}; with one descriptor {ordered:?} and {closing:?}; the \
                 control {stopped:?}; {before} and {after} descriptors; a child that leads no \
                 group {grouped:?}"
            );
        }
        std::process::exit(if held && unseen { 42 } else { 3 });
    }
    held_as_role(name, DESCRIPTORS_ROLE);
}

#[test]
fn the_descriptors_role_runs_only_with_the_token_of_its_start() {
    let name = "a_stop_at_the_descriptor_limit_kills_its_group_by_the_id_or_stops_it_in_order";
    runs_its_own_rows(module_path!(), name, DESCRIPTORS_ROLE, &[], 1);
}

/// `admitted_bound` is one second short of the longest whole number of seconds that the monotonic
/// clock holds past its reading at the call. The clock holds the bound at each reading within a
/// second after the call. Adding the bound to a reading at least two seconds after the call overflows.
fn admitted_bound() -> Duration {
    let now = Instant::now();
    let (mut held, mut past) = (0, u64::MAX);
    while past - held > 1 {
        let middle = held + (past - held) / 2;
        if now.checked_add(Duration::from_secs(middle)).is_some() {
            held = middle;
        } else {
            past = middle;
        }
    }
    Duration::from_secs(held - 1)
}

/// After an entry refusal and the reap of that attempt's leader, a row starts another attempt only
/// while less than `ADMITS` has elapsed since the row's start. The entry accepts a bound whose clock
/// reading is less than a second old. The two rows' allowances and their last attempts, each under
/// [`HELD`], together stay under the 120 seconds that the restarted run of the case is given.
const ADMITS: Duration = Duration::from_secs(30);

/// `ending_at_term` starts a shell that leads a process group of its own and blocks in `read` on a
/// pipe whose writer the returned `Held` owns, after [`sole_waiter`], and returns once the leader's
/// command name reads `sh`. `env --default-signal=TERM` sets `SIGTERM` to its default action ahead
/// of that exec, so `SIGTERM` ends the returned leader when this process inherited `SIGTERM`
/// ignored. The leader exits when the pipe's last writer closes, as when the test process ends.
fn ending_at_term() -> Held {
    use std::os::unix::process::CommandExt;
    sole_waiter();
    let leader = Command::new("/usr/bin/env")
        .args(["--default-signal=TERM", "sh", "-c", "read line"])
        .env_remove("TMOUT")
        .stdin(std::process::Stdio::piped())
        .process_group(0)
        .spawn();
    let child = Held::new(leader.expect("the leader starts"));
    let comm = format!("/proc/{}/comm", child.id());
    let named = super::polled(WAIT, PAUSE, &|| false, || {
        let name = std::fs::read_to_string(&comm)?;
        Ok((name == "sh\n").then_some(()))
    });
    let named = named.expect("the leader's name reads");
    assert!(named.is_some(), "the leader runs sh within {WAIT:?}");
    child
}

/// `stopped_at_a_fresh_bound` takes a bound from a fresh clock reading and runs one stop under it,
/// as the grace where `by` is `SIGTERM` and as the reap's limit otherwise. It returns the stop's
/// result, `sent` and whether the leader's pin read as reaped when the stop returned. For each
/// signal, `sent` holds the signal and whether a clock reading at the sender's call still held the
/// bound. Each call of the sender returns once a clock reading plus the bound overflows, so the
/// grace and the reap start past that reading.
///
/// Where `by` is `SIGTERM` the leader takes SIGTERM at its default action. The sender records
/// SIGTERM and returns success; the stop's check sends SIGTERM through the pin at each of its
/// calls and returns `false`. If the grace period continues after its first read of a running
/// leader, the stop calls the check, and SIGTERM ends the leader. The sender delivers SIGKILL
/// through the pin. A leader still running after the grace period therefore exits with SIGKILL
/// status.
///
/// Otherwise the leader ignores SIGTERM, and the sender records each requested signal and returns
/// success. On the second `ask` call after the SIGKILL request, `ask` sends SIGKILL through
/// `leader` and waits for the leader to exit. If the reap reaches its second state query, it
/// reaps the leader; a reap that ends at its first check of the time returns `Running`.
///
/// The stop runs under [`under_a_watchdog`] with [`HELD`] as the limit and the writer of the
/// leader's pipe as its release: `None` as the first value is a stop that the watchdog released.
/// The check panics where its SIGTERM fails.
fn stopped_at_a_fresh_bound(by: i32) -> (Option<FreshStop>, bool) {
    use std::os::fd::AsFd;
    let graced = by == libc::SIGTERM;
    let mut child = if graced {
        ending_at_term()
    } else {
        held_ignoring_term()
    };
    let mut alive = child.stdin.take();
    let leader = identity(&child);
    let (handle, pinned) = (&mut child.child, &child.pinned);
    let bound = admitted_bound();
    let returned = under_a_watchdog(&mut alive, HELD, || {
        let (mut sent, asked) = (Vec::new(), std::cell::Cell::new(None::<usize>));
        let mut send = |_: libc::pid_t, signal: i32| {
            sent.push((signal, Instant::now().checked_add(bound).is_some()));
            while Instant::now().checked_add(bound).is_some() {
                std::thread::sleep(PAUSE);
            }
            if signal == libc::SIGKILL && graced {
                return pinned.signal(libc::SIGKILL);
            }
            if signal == libc::SIGKILL {
                asked.set(Some(0));
            }
            Ok(true)
        };
        let mut ask = |when| {
            if let Some(count) = asked.get() {
                asked.set(Some(count + 1));
                if count == 1 {
                    leader.kill()?;
                    let ended = readable(pinned.as_fd(), WAIT);
                    assert!(ended, "the leader ends at its SIGKILL within {WAIT:?}");
                }
            }
            leader.state(when)
        };
        let ends = || {
            let signalled = pinned.signal(libc::SIGTERM);
            signalled.expect("the check's SIGTERM goes through the pin");
            false
        };
        let stop = if graced {
            super::GroupStop::new(bound, Some(&ends), Some(WAIT), PAUSE)
        } else {
            super::GroupStop::new(Duration::from_millis(50), None, Some(bound), PAUSE)
        };
        let procfs = Path::new("/proc");
        let mut kill = || leader.kill();
        let stopped = super::stop_with(handle, &stop, procfs, &mut send, &mut ask, &mut kill);
        (stopped, sent)
    });
    (returned, pinned.reaped())
}

/// What one stop of [`stopped_at_a_fresh_bound`] returned: its result and its `sent`.
type FreshStop = (std::io::Result<super::GroupStopped>, Vec<(i32, bool)>);

/// [`under_a_watchdog`] waits `HELD` for one stop of [`stopped_at_a_fresh_bound`] before closing
/// the pipe writer. A clock reading two seconds after the bound's calculation overflows when
/// added to the bound. The sender resumes when a poll observes overflow.
const HELD: Duration = Duration::from_secs(20);

/// With a bound from a fresh clock reading as the grace period, the stop reaps the leader with
/// `SIGTERM` status. With such a bound as the reap's limit, a leader that ignores `SIGTERM` outlives
/// the grace period, and the stop reaps it with `SIGKILL` status. In both rows the sender returns
/// once a clock reading plus the bound overflows, and the leader ends past that reading: at the
/// grace's check in the first row and at the reap's second question in the second.
///
/// The stop's entry reads the clock after the row's bound did. A stop that returns `InvalidInput`
/// with `SIGKILL` as its one recorded signal rejected its bound at entry and sent its cleanup's one
/// group signal. The row asserts that the clock reading at that signal was past the bound, as every
/// reading after a rightful refusal is, and that the cleanup reaped the leader. If elapsed time is
/// below [`ADMITS`], the row runs again with a new leader and a new bound; otherwise the row fails.
/// Every other result is the row's result, so `InvalidInput` after a recorded `SIGTERM` fails the
/// row. If the watchdog releases the stop, the row panics with its name and [`HELD`].
#[test]
fn a_bound_the_clock_held_at_the_start_holds_to_the_stop_s_end() {
    for (name, by) in [("grace", libc::SIGTERM), ("reap", libc::SIGKILL)] {
        let begun = Instant::now();
        let (stopped, sent, reaped) = loop {
            let (returned, reaped) = stopped_at_a_fresh_bound(by);
            let Some((stopped, sent)) = returned else {
                panic!("{name}: the stop ran past {HELD:?} and the watchdog released it");
            };
            let refused =
                matches!(&stopped, Err(error) if error.kind() == std::io::ErrorKind::InvalidInput);
            if !(refused && matches!(sent[..], [(libc::SIGKILL, _)])) {
                break (stopped, sent, reaped);
            }
            assert_eq!(
                sent,
                [(libc::SIGKILL, false)],
                "{name}: the entry refused a bound the clock still held"
            );
            assert!(reaped, "{name}: the cleanup behind a refused bound reaps");
            assert!(
                begun.elapsed() < ADMITS,
                "{name}: the stop's entry refused each fresh bound for {ADMITS:?}"
            );
        };
        assert!(
            matches!(stopped, Ok(super::GroupStopped::Reaped(status)) if status.signal() == Some(by)),
            "{name}: {stopped:?}"
        );
        let signals: Vec<i32> = sent.iter().map(|&(signal, _)| signal).collect();
        assert_eq!(signals, [libc::SIGTERM, libc::SIGKILL], "{name}");
        assert!(reaped, "{name}: the stop reaps the leader");
    }
}

/// The case above passes in a test process that ignores `SIGTERM` and in one that blocks it: the
/// grace row's leader starts with `SIGTERM` unblocked and at its default action, so the `SIGTERM`
/// that the grace's check sends through the pin ends it.
#[test]
fn the_case_of_a_held_bound_passes_under_an_ignored_and_under_a_blocked_sigterm() {
    let name = "a_bound_the_clock_held_at_the_start_holds_to_the_stop_s_end";
    for option in ["--ignore-signal=TERM", "--block-signal=TERM"] {
        crate::restart::passes_under(module_path!(), name, &[option]);
    }
}

/// The case of a failed signal behind a reap passes in a test process that ignores `SIGTERM` and
/// in one that blocks it: [`beside`] starts its second child with `SIGTERM` unblocked and at its
/// default action.
#[test]
fn the_case_of_a_failed_signal_behind_a_reap_passes_under_an_ignored_and_under_a_blocked_sigterm() {
    let name = "a_failed_signal_after_a_reap_elsewhere_sends_no_further_signal";
    for option in ["--ignore-signal=TERM", "--block-signal=TERM"] {
        crate::restart::passes_under(module_path!(), name, &[option]);
    }
}

/// Closing the last pipe writer gives the shell's `read` EOF, so the shell exits even though it
/// ignores `SIGTERM`.
#[test]
fn a_leader_that_ignores_sigterm_ends_when_its_pipe_s_writer_closes() {
    let mut child = held_ignoring_term();
    drop(child.stdin.take());
    let ended = held_ended(child.id());
    assert!(
        matches!(ended, super::Held::Ended(code) if code >= 0),
        "{ended:?}"
    );
    child.wait().expect("the case reaps its child");
}

#[test]
fn the_starters_of_a_leader_refuse_a_process_that_ignores_sigchld() {
    let name = "the_starters_of_a_leader_refuse_a_process_that_ignores_sigchld";
    type Starter = Box<dyn Fn() -> Held + std::panic::UnwindSafe>;
    let starters: [(&str, Starter); 5] = [
        (
            "group_leader",
            Box::new(|| Held::new(group_leader("exec sleep 120"))),
        ),
        ("ending_at_term", Box::new(ending_at_term)),
        ("held_ignoring_term", Box::new(held_ignoring_term)),
        ("lingerer", Box::new(|| lingerer().0)),
        ("piped", Box::new(|| piped("exec sleep 120"))),
    ];
    let waits = super::refuse_ignored_sigchld().is_ok();
    let text_of = |panic: Box<dyn std::any::Any + Send>| {
        let text = panic.downcast_ref::<String>().cloned();
        let literal = panic.downcast_ref::<&str>().map(|text| (*text).to_owned());
        text.or(literal).unwrap_or_default()
    };
    for (starter, start) in starters {
        match std::panic::catch_unwind(start) {
            Ok(mut child) => {
                assert!(waits, "{starter} started a leader under an ignored SIGCHLD");
                child.kill().expect("the case kills its child");
                child.wait().expect("the case reaps its child");
            }
            Err(panic) => {
                let text = text_of(panic);
                assert!(!waits, "{starter} refused a process that waits: {text}");
                assert!(text.contains(super::SIGCHLD_IGNORED), "{starter}: {text}");
            }
        }
    }
    if waits {
        crate::restart::passes_under(module_path!(), name, &["--ignore-signal=CHLD"]);
        return;
    }
    let bare = Command::new("sh")
        .args(["-c", "read line"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("the bare child starts");
    let guarded = std::panic::AssertUnwindSafe(|| Held::new(bare));
    let refused = std::panic::catch_unwind(guarded).err().map(text_of);
    assert_eq!(refused.as_deref(), Some(UNWAITED));
}

const ELSEWHERE_ROLE: &str = "KESTRIKE_PROCESS_ELSEWHERE_ROLE";

/// A wait outside the stop that reaps the leader frees its id, so the role runs these three stops in
/// a process whose one thread starts one child at a time: no other child can take the freed id. If
/// the closing sender reaps the leader, the first state check of the reap returns `Held::Gone`, and
/// the stop returns `ReapedElsewhere` with zero calls of the leader's kill. If that kill reaps the
/// leader and then returns `ESRCH`, the next state check returns `Held::Gone` and the stop returns
/// the same result. After the third stop sends SIGKILL, its state callback observes the leader's
/// end, reaps the leader outside the stop and returns `Held::Ended`: the stop's `try_wait` then
/// gets `ECHILD`, and the stop returns `ReapedElsewhere`. After the outside reap,
/// `pinned.signal(0)` reports the leader gone, so `Held::drop` returns immediately.
///
/// The first two stops make zero waits through the handle and the third makes one poll. Each leader
/// blocks in `read` on a pipe whose writer the role's process holds, so the leader's `read` ends
/// when that process ends. Each `kill` that a stop is to leave uncalled sends SIGKILL through the
/// leader's identity, so a stop that calls it and then waits for the leader's end returns.
#[test]
fn an_unbounded_reap_reports_a_leader_reaped_elsewhere() {
    let name = "an_unbounded_reap_reports_a_leader_reaped_elsewhere";
    if started_again(ELSEWHERE_ROLE).is_some() {
        let stop = super::GroupStop::new(Duration::from_millis(50), None, None, PAUSE);
        let procfs = Path::new("/proc");
        let mut child = piped("read line");
        let mut kills = 0;
        let (closing, first) = {
            let pinned = &child.pinned;
            let leader = identity(&child);
            let mut send = |group: libc::pid_t, signal: i32| {
                let mut real = |group, signal| group_signal(pinned, group, signal);
                if signal != libc::SIGKILL {
                    return real(group, signal);
                }
                reaped_where_taken(pinned, group, signal, &mut real)
            };
            let mut ask = |asked| leader.state(asked);
            let mut kill = || {
                kills += 1;
                leader.kill()
            };
            let handle = &mut child.child;
            waits_of(|| super::stop_with(handle, &stop, procfs, &mut send, &mut ask, &mut kill))
        };
        let reaped = child.pinned.reaped();
        drop(child);
        let mut child = piped("read line");
        let (mut asked, mut freed) = (0, false);
        let (unfound, second) = {
            let pinned = &child.pinned;
            let leader = identity(&child);
            let mut ask = |asked| leader.state(asked);
            let mut kill = || {
                asked += 1;
                if freed {
                    return Err(refusal(libc::EPERM));
                }
                leader.kill()?;
                reap_outside(pinned);
                freed = true;
                Err(refusal(libc::ESRCH))
            };
            let mut send = |_: libc::pid_t, _: i32| Ok(true);
            let handle = &mut child.child;
            waits_of(|| super::stop_with(handle, &stop, procfs, &mut send, &mut ask, &mut kill))
        };
        drop(child);
        let mut child = piped("read line");
        let (mut spared, mut emptied) = (0, false);
        let (waited, third) = {
            let pinned = &child.pinned;
            let leader = identity(&child);
            let killed = std::cell::Cell::new(false);
            let mut send = |group: libc::pid_t, signal: i32| {
                let delivered = group_signal(pinned, group, signal);
                if signal == libc::SIGKILL && matches!(delivered, Ok(true)) {
                    killed.set(true);
                }
                delivered
            };
            let mut ask = |asked| {
                let answer = leader.state(asked)?;
                if !killed.get() || emptied {
                    return Ok(answer);
                }
                reap_outside(pinned);
                emptied = true;
                Ok(super::Held::Ended(-libc::SIGKILL))
            };
            let mut kill = || {
                spared += 1;
                leader.kill()
            };
            let handle = &mut child.child;
            waits_of(|| super::stop_with(handle, &stop, procfs, &mut send, &mut ask, &mut kill))
        };
        drop(child);
        let elsewhere = |stopped: &std::io::Result<super::GroupStopped>| {
            matches!(stopped, Ok(super::GroupStopped::ReapedElsewhere))
        };
        let held = elsewhere(&closing) && kills == 0 && reaped && elsewhere(&unfound) && asked == 1;
        let held = held && elsewhere(&waited) && emptied && spared == 0;
        let held = held && (first, second, third) == ((0, 0), (0, 0), (1, 0));
        if !held {
            eprintln!(
                "at the closing signal {closing:?} with {kills} kills and {first:?} waits, reaped: \
                 {reaped}; behind ESRCH {unfound:?} with {asked} kills and {second:?} waits; behind \
                 an ended answer {waited:?} with {spared} kills and {third:?} waits, reaped: {emptied}"
            );
        }
        std::process::exit(if held { 42 } else { 3 });
    }
    held_as_role(name, ELSEWHERE_ROLE);
}

/// `held_as_role` starts a new process of the current test executable to run only this module's
/// `name` case on one test thread, with a start token under `variable`.
///
/// # Panics
///
/// The role's process ends with another code than 42, runs past 120 seconds, or leaves its start
/// token unclaimed.
fn held_as_role(name: &str, variable: &str) {
    let id = module_path!()
        .split_once("::")
        .expect("a module of the crate");
    let id = format!("{}::{name}", id.1);
    let mut role = Command::new(std::env::current_exe().expect("the test executable"));
    role.args([id.as_str(), "--exact", "--nocapture", "--test-threads=1"]);
    let start = Start::of(&mut role, variable);
    let output = crate::restart::bounded(role, Duration::from_secs(120));
    start.expect_taken();
    assert_eq!(
        output.status.code(),
        Some(42),
        "the role ran and its checks held: {:?}\n{}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn the_elsewhere_role_runs_only_with_the_token_of_its_start() {
    let name = "an_unbounded_reap_reports_a_leader_reaped_elsewhere";
    runs_its_own_rows(module_path!(), name, ELSEWHERE_ROLE, &[], 1);
}

/// The kernel refuses this stand-in's text with `ENOEXEC`. A shell that runs the text writes `ran`
/// beside the file.
const REFUSED: &str = "echo ran > \"${0%/*}/ran\"\n";

const LATER: &str =
    "#!/bin/sh\ncase \"$0\" in */*) echo ran > \"${0%/*}/later\" ;; *) echo ran > later ;; esac\n";

/// `output_of` starts `command` with its output captured and returns the output of a child that
/// exits within a minute; `output_of` kills and reaps a child that exceeds the deadline and
/// returns an error.
fn output_of(command: &mut Command) -> std::io::Result<std::process::Output> {
    let child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()?;
    super::captured_within(child, Duration::from_secs(60), &Interrupt::new())
        .expect("the case records no signal")?
        .ok_or_else(|| std::io::Error::other("the child outlived its minute"))
}

/// `ambient` is the name of a variable of the test process, the first it holds of six that a shell
/// imports and leaves unset where its own environment lacks them, and that a case gives no child.
///
/// # Panics
///
/// The test process holds none of the six, so a case has no variable to probe.
pub(crate) fn ambient() -> &'static str {
    [
        "HOME",
        "USER",
        "LOGNAME",
        "LANG",
        "CARGO_MANIFEST_DIR",
        "TMPDIR",
    ]
    .into_iter()
    .find(|name| std::env::var_os(name).is_some())
    .expect("the test process holds HOME, USER, LOGNAME, LANG, CARGO_MANIFEST_DIR or TMPDIR")
}

/// `probe` is shell text that prints `present` where the shell's own environment holds `name` and
/// `absent` where it lacks it, by the shell's parameter expansion alone.
pub(crate) fn probe(name: &str) -> String {
    format!("if [ \"${{{name}+x}}\" = x ]; then echo present; else echo absent; fi")
}

fn through_hook(
    command: &mut Command,
    environment: super::Environment,
) -> std::io::Result<std::process::Output> {
    super::exec_last(command, environment)?;
    output_of(command)
}

fn private_dir(path: &Path) {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(path)
        .expect("the directory is new");
}

fn stands(path: &Path) -> bool {
    path.try_exists().expect("the entry's status reads")
}

#[test]
fn the_last_hook_reports_a_refused_file_where_the_library_start_runs_it_by_a_shell() {
    use std::os::unix::process::CommandExt;
    for bare in [true, false] {
        let scratch = crate::paths::tests::Scratch::new("exec-refused");
        let tool = scratch.0.join("tool");
        crate::fixtures::tests::script(&tool, REFUSED);
        let command = || {
            let mut command = if bare {
                Command::new("tool")
            } else {
                Command::new(&tool)
            };
            command.env("PATH", &scratch.0);
            command
        };
        let refused = through_hook(&mut command(), super::Environment::Inherited)
            .expect_err("the kernel refuses the file");
        assert_eq!(refused.raw_os_error(), Some(libc::ENOEXEC), "{bare}");
        assert!(!stands(&scratch.0.join("ran")), "{bare}");
        if cfg!(not(target_env = "gnu")) {
            continue;
        }
        let mut library = command();
        // SAFETY: the hook calls nothing.
        unsafe {
            library.pre_exec(|| Ok(()));
        }
        let ran = output_of(&mut library).expect("glibc's start runs a shell");
        assert!(ran.status.success(), "{bare}: {ran:?}");
        assert!(stands(&scratch.0.join("ran")), "{bare}");
    }
}

#[derive(Clone, Copy, Debug)]
enum First {
    Missing,
    Plain,
    Directory,
    NoInterpreter,
    UnderFile,
    Loop,
    Refused,
}

#[test]
fn the_search_passes_a_missing_or_denied_candidate_and_ends_at_a_refused_one() {
    let rows = [
        (First::Missing, true, None),
        (First::Plain, true, None),
        (First::Directory, true, None),
        (First::NoInterpreter, true, None),
        (First::UnderFile, true, None),
        (First::Loop, true, Some(libc::ELOOP)),
        (First::Refused, true, Some(libc::ENOEXEC)),
        (First::Missing, false, Some(libc::ENOENT)),
        (First::Plain, false, Some(libc::EACCES)),
        (First::NoInterpreter, false, Some(libc::ENOENT)),
    ];
    for (first, later, error) in rows {
        let scratch = crate::paths::tests::Scratch::new("exec-search");
        let (one, two) = (scratch.0.join("one"), scratch.0.join("two"));
        private_dir(&one);
        private_dir(&two);
        match first {
            First::Missing => {}
            First::Plain => {
                std::fs::write(one.join("tool"), "plain\n").expect("the file is written")
            }
            First::Directory => private_dir(&one.join("tool")),
            First::NoInterpreter => {
                crate::fixtures::tests::script(&one.join("tool"), "#!/nonexistent/interpreter\n");
            }
            First::UnderFile => std::fs::write(one.join("file"), "plain\n").expect("written"),
            First::Loop => {
                std::os::unix::fs::symlink("tool", one.join("tool")).expect("the link is made");
            }
            First::Refused => crate::fixtures::tests::script(&one.join("tool"), REFUSED),
        }
        let first = match first {
            First::UnderFile => one.join("file"),
            _ => one.clone(),
        };
        if later {
            crate::fixtures::tests::script(&two.join("tool"), LATER);
        }
        let path = std::env::join_paths([&first, &two]).expect("the entries hold no colon");
        let mut command = Command::new("tool");
        command.env_clear().env("PATH", path);
        let done = through_hook(&mut command, super::Environment::Cleared);
        let code = done.as_ref().err().and_then(std::io::Error::raw_os_error);
        assert_eq!(code, error, "{first:?} {later}: {done:?}");
        assert_eq!(done.is_ok(), error.is_none(), "{first:?} {later}: {done:?}");
        assert_eq!(
            stands(&two.join("later")),
            error.is_none(),
            "{first:?} {later}"
        );
        assert!(!stands(&one.join("ran")), "{first:?} {later}");
    }
}

#[test]
fn a_search_that_ends_on_a_file_in_an_entry_s_place_gives_enotdir() {
    let scratch = crate::paths::tests::Scratch::new("exec-notdir");
    let (missing, file) = (scratch.0.join("missing"), scratch.0.join("file"));
    std::fs::write(&file, "plain\n").expect("the file is written");
    let path = std::env::join_paths([&missing, &file]).expect("the entries hold no colon");
    let mut command = Command::new("tool");
    command.env_clear().env("PATH", path);
    let done = through_hook(&mut command, super::Environment::Cleared);
    let code = done.as_ref().err().and_then(std::io::Error::raw_os_error);
    assert_eq!(code, Some(libc::ENOTDIR), "{done:?}");
}

#[test]
fn a_relative_entry_and_an_empty_entry_are_read_against_the_child_s_directory() {
    for path in ["bin", "", "missing:"] {
        let scratch = crate::paths::tests::Scratch::new("exec-relative");
        let home = scratch.0.join(if path == "bin" { "bin" } else { "" });
        if path == "bin" {
            private_dir(&home);
        }
        crate::fixtures::tests::script(&home.join("tool-of-the-last-hook"), LATER);
        let empty = crate::paths::tests::Scratch::new("exec-relative-empty");
        let command = |placed: bool| {
            let mut command = Command::new("tool-of-the-last-hook");
            command.env_clear().env("PATH", path);
            command.current_dir(if placed { &scratch.0 } else { &empty.0 });
            command
        };
        let done = through_hook(&mut command(true), super::Environment::Cleared)
            .expect("the program in the child's directory starts");
        assert!(done.status.success(), "{path:?}: {done:?}");
        assert!(stands(&home.join("later")), "{path:?}");
        let stray = through_hook(&mut command(false), super::Environment::Cleared)
            .expect_err("the empty directory holds no such program");
        assert_eq!(stray.raw_os_error(), Some(libc::ENOENT), "{path:?}");
    }
}

/// Each row scripts the result of one attempt after another and holds the search's result and
/// the count of attempts: each error of the six passes the search on to a candidate that starts,
/// a denial is reported behind a later error of the six, the last error is reported where no
/// candidate was denied, any other error ends the search at its candidate, and an empty list
/// fails with `ENOENT` and no attempt.
#[test]
fn the_search_s_rule_passes_six_errors_on_and_reports_a_denial_or_the_last_error() {
    const STARTED: i32 = 0;
    let candidates: Vec<std::ffi::CString> = ["a", "b", "c"]
        .map(|name| std::ffi::CString::new(name).expect("a name holds no NUL"))
        .to_vec();
    let search = |scripted: &[i32], listed: usize| {
        let mut attempts = 0;
        let result = super::tried(&candidates[..listed], |_| {
            let code = scripted[attempts];
            attempts += 1;
            if code == STARTED {
                Ok(attempts)
            } else {
                Err(std::io::Error::from_raw_os_error(code))
            }
        });
        (result.map_err(|error| error.raw_os_error()), attempts)
    };
    let passed = [
        libc::ENOENT,
        libc::ENOTDIR,
        libc::EACCES,
        libc::ESTALE,
        libc::ENODEV,
        libc::ETIMEDOUT,
    ];
    for code in passed {
        assert_eq!(search(&[code, STARTED, STARTED], 3), (Ok(2), 2), "{code}");
    }
    let (denied, stale, missing) = (libc::EACCES, libc::ESTALE, libc::ENOENT);
    assert_eq!(search(&[denied, stale, missing], 3), (Err(Some(denied)), 3));
    assert_eq!(search(&[denied, missing, stale], 3), (Err(Some(denied)), 3));
    assert_eq!(
        search(&[missing, stale, libc::ENODEV], 3),
        (Err(Some(libc::ENODEV)), 3)
    );
    assert_eq!(
        search(&[denied, libc::ENOEXEC, STARTED], 3),
        (Err(Some(libc::ENOEXEC)), 2)
    );
    assert_eq!(
        search(&[libc::ELOOP, STARTED, STARTED], 3),
        (Err(Some(libc::ELOOP)), 1)
    );
    assert_eq!(search(&[], 0), (Err(Some(missing)), 0));
}

#[test]
fn a_glibc_version_spawns_from_2_28_and_with_a_working_directory_from_2_29() {
    for (version, plain, directed) in [
        ("2.23", false, false),
        ("2.24", false, false),
        ("2.27", false, false),
        ("2.28", true, false),
        ("2.29", true, true),
        ("2.34", true, true),
        ("2.34.1", true, true),
        ("3.0", true, true),
        ("1.99", false, false),
        ("glibc", false, false),
        ("", false, false),
        ("2", false, false),
        ("2.x", false, false),
        ("-2.34", false, false),
    ] {
        let held = (super::spawns(version, false), super::spawns(version, true));
        assert_eq!(held, (plain, directed), "{version:?}");
    }
}

/// The `2.34.\xff` case distinguishes strict UTF-8 validation from lossy decoding,
/// which would admit both commands as glibc 2.34.
#[test]
fn the_detection_reads_the_version_the_link_and_the_command_s_working_directory() {
    let admitted = |version: &[u8], linked: bool, directed: bool| {
        let version = std::ffi::CStr::from_bytes_with_nul(version).expect("the text ends in a NUL");
        let mut command = Command::new("/bin/true");
        if directed {
            command.current_dir("/");
        }
        super::spawnable(version, linked, &command)
    };
    for (version, linked, plain, directed) in [
        (&b"2.27\0"[..], false, false, false),
        (b"2.28\0", false, true, false),
        (b"2.29\0", false, true, true),
        (b"2.34\0", false, true, true),
        (b"2.34\0", true, true, false),
        (b"2.27\0", true, false, false),
        (b"2.34\xff\0", false, false, false),
        (b"2.34.\xff\0", false, false, false),
    ] {
        for (directs, admits) in [(false, plain), (true, directed)] {
            assert_eq!(
                admitted(version, linked, directs),
                admits,
                "{version:?} {linked} {directs}"
            );
        }
    }
}

/// Each row passes `started_by` a predicate that calls `spawnable` with the row's glibc version
/// and linkage, and settings that give a working directory or none. Where the predicate is
/// `false` for the settled command (2.27, 2.28 with a working directory, a static link with
/// one) the start takes the hook path: the settings run once, on a command named by the bare
/// program, the program of the second `PATH` entry starts and uses the configured working
/// directory when the row specifies one, and an executable text file with no `#!` line fails
/// with `ENOEXEC` while the marker its text would write stays absent. Under 2.28 with dynamic
/// linkage or 2.34 with static linkage, when neither row sets a working directory, the settings
/// see the bare program and then each candidate's path, and under 2.29, which admits a working
/// directory, the candidates alone. The injected version and linkage select the branch; the
/// host's C library starts the child. A row that takes the search by one candidate each runs
/// where `host_spawns` holds for its working directory.
#[test]
fn a_command_the_detection_turns_away_starts_on_the_hook_path_and_no_shell_runs_its_file() {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::fs::DirBuilderExt;
    use std::process::Stdio;
    let scratch = crate::paths::tests::Scratch::new("spawn-fallback");
    let (first, second) = (scratch.0.join("first"), scratch.0.join("second"));
    for directory in [&first, &second] {
        std::fs::DirBuilder::new()
            .mode(0o700)
            .create(directory)
            .expect("the directory is new");
    }
    crate::fixtures::tests::script(&second.join("tool"), "#!/bin/sh\necho started; pwd -P\n");
    crate::fixtures::tests::script(&second.join("text"), "echo ran > \"${0%/*}/ran\"\n");
    let path = std::env::join_paths([&first, &second]).expect("the entries hold no colon");
    let environ = vec![(OsString::from("PATH"), path)];
    let here = std::fs::canonicalize(&second).expect("the second entry resolves");
    for (version, linked, directed, hook, asked) in [
        (c"2.27", false, false, true, true),
        (c"2.28", false, true, true, true),
        (c"2.34", true, true, true, true),
        (c"2.28", false, false, false, true),
        (c"2.34", true, false, false, true),
        (c"2.29", false, true, false, false),
    ] {
        let row = format!("{version:?} {linked} {directed}");
        if !hook && !host_spawns(directed) {
            continue;
        }
        let spawns = |command: &Command| super::spawnable(version, linked, command);
        let started = |name: &str| {
            let mut seen: Vec<OsString> = Vec::new();
            let child = super::started_by(
                OsStr::new(name),
                &environ,
                super::Overlong::Refused,
                &mut |command| {
                    seen.push(command.get_program().to_owned());
                    command
                        .stdin(Stdio::null())
                        .stdout(Stdio::piped())
                        .stderr(Stdio::null());
                    if directed {
                        command.current_dir(&second);
                    }
                    Ok(())
                },
                &spawns,
                &super::sigchld_ignored,
            );
            (child, seen)
        };
        let expected = |name: &str| {
            let mut expected = Vec::new();
            if asked {
                expected.push(OsString::from(name));
            }
            if !hook {
                expected.extend([&first, &second].map(|entry| entry.join(name).into_os_string()));
            }
            expected
        };
        let (child, seen) = started("tool");
        let child = child.expect("the program of the second entry starts");
        let done = super::captured_within(child, Duration::from_secs(60), &Interrupt::new())
            .expect("the case records no signal")
            .expect("the child's output is read")
            .expect("the child ends within a minute");
        assert_eq!(seen, expected("tool"), "{row}");
        let printed = String::from_utf8(done.stdout).expect("the output is UTF-8");
        let mut lines = printed.lines();
        assert_eq!(lines.next(), Some("started"), "{row}");
        if directed {
            assert_eq!(lines.next().map(Path::new), Some(here.as_path()), "{row}");
        }
        let (refused, seen) = started("text");
        let refused = match refused {
            Err(error) => error,
            Ok(mut child) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{row}: a file the kernel refuses started");
            }
        };
        assert_eq!(refused.raw_os_error(), Some(libc::ENOEXEC), "{row}");
        assert_eq!(seen, expected("text"), "{row}");
        assert!(!second.join("ran").exists(), "{row}: a shell ran the file");
    }
}

/// Under musl a child without `PATH` is searched along musl's own default.
#[cfg(target_env = "musl")]
#[test]
fn a_child_without_a_path_is_searched_along_musl_s_default_under_musl() {
    let listed = super::candidates(std::ffi::OsStr::new("t"), None, super::Overlong::Refused)
        .expect("the list is built");
    let listed: Vec<&[u8]> = listed
        .iter()
        .map(|candidate| candidate.as_bytes())
        .collect();
    let expected: [&[u8]; 3] = [b"/usr/local/bin/t", b"/bin/t", b"/usr/bin/t"];
    assert_eq!(listed, expected);
}

#[test]
fn the_candidates_follow_the_entries_of_the_path_in_order() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let list = |program: &str, path: Option<&[u8]>| -> Vec<String> {
        super::candidates(
            OsStr::new(program),
            path.map(OsStr::from_bytes),
            super::Overlong::Refused,
        )
        .expect("the candidates are built")
        .into_iter()
        .map(|candidate| candidate.into_string().expect("a candidate is UTF-8"))
        .collect()
    };
    assert_eq!(list("a/b", Some(b"/x")), ["a/b"]);
    assert_eq!(list("", Some(b"/x")), [""]);
    assert_eq!(
        list("t", Some(b"/x:a::/a/:/a//:/://")),
        ["/x/t", "a/t", "./t", "/a/t", "/a//t", "/t", "//t"]
    );
    assert_eq!(list("t", Some(b"")), ["./t"]);
    let name = "n".repeat(libc::NAME_MAX as usize);
    assert_eq!(
        list(&name, Some(b"/x::")),
        [
            format!("/x/{name}"),
            format!("./{name}"),
            format!("./{name}")
        ]
    );
    let over = super::candidates(
        OsStr::new(&format!("{name}n")),
        Some(OsStr::new("/x::")),
        super::Overlong::Refused,
    )
    .expect_err("a searched name past NAME_MAX is refused in the parent");
    assert_eq!(over.raw_os_error(), Some(libc::ENAMETOOLONG));
    assert_eq!(
        list(&format!("{name}n/"), Some(b"/x")),
        [format!("{name}n/")]
    );
    let refused = |path: &str| {
        let refused = super::candidates(
            OsStr::new("t"),
            Some(OsStr::new(path)),
            super::Overlong::Refused,
        )
        .expect_err("an overlong entry ahead of the last is refused");
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput);
        assert_eq!(refused.to_string(), super::OVERLONG);
    };
    let long = "e".repeat(libc::PATH_MAX as usize);
    refused(&format!("{long}:/x"));
    refused(&format!("/x:{long}:/y"));
    assert_eq!(list("a/t", Some(format!("{long}:/x").as_bytes())), ["a/t"]);
    let behind = format!("/x:{long}");
    assert_eq!(list("t", Some(behind.as_bytes())), ["/x/t"]);
    assert_eq!(list("t", Some(long.as_bytes())), Vec::<String>::new());
    let short = &long[1..];
    let fits = format!("{short}:/x");
    assert_eq!(
        list("t", Some(fits.as_bytes())),
        [format!("{short}/t"), "/x/t".to_owned()]
    );
    let closed = format!("{short}/");
    refused(&format!("{closed}:/x"));
    let behind = format!("/x:{closed}");
    assert_eq!(list("t", Some(behind.as_bytes())), ["/x/t"]);
    let under = &closed[1..];
    assert_eq!(list("t", Some(under.as_bytes())), [format!("{under}t")]);
    let default = super::default_path().expect("the C library names a default path");
    let default = String::from_utf8(default).expect("the default path is UTF-8");
    let entries: Vec<String> = default
        .split(':')
        .map(|entry| format!("{entry}/t"))
        .collect();
    assert!(entries.contains(&"/usr/bin/t".to_owned()), "{default}");
    assert_eq!(list("t", None), entries);
}

/// `entries` returns the entries `env -0` printed. A failure's message holds the exit status alone,
/// so a failing run prints no value of an environment.
fn entries(done: &std::process::Output) -> Vec<Vec<u8>> {
    assert!(done.status.success(), "env ended with {}", done.status);
    let mut entries: Vec<Vec<u8>> = done
        .stdout
        .split(|&byte| byte == 0)
        .map(<[u8]>::to_vec)
        .collect();
    assert!(
        entries.pop() == Some(Vec::new()),
        "the output ends with a NUL"
    );
    entries
}

fn entry(name: &std::ffi::OsStr, value: &std::ffi::OsStr) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    [name.as_bytes(), b"=", value.as_bytes()].concat()
}

#[test]
fn the_image_carries_the_environment_the_library_would_install() {
    use std::collections::BTreeMap;
    use std::ffi::OsString;
    let printer = || {
        let mut command = Command::new("/usr/bin/env");
        command.arg("-0");
        command
    };
    let own: BTreeMap<OsString, OsString> = std::env::vars_os().collect();
    let (present, _) = own.iter().next().expect("the test process has a variable");
    let added = "KESTRIKE_TOOLS_LAST_HOOK_CASE";
    assert!(!own.contains_key(std::ffi::OsStr::new(added)));

    let mut cleared = printer();
    cleared
        .env_clear()
        .env("B", "2")
        .env("A", "1")
        .env("C", "3");
    cleared.env_remove("C");
    let done = through_hook(&mut cleared, super::Environment::Cleared).expect("env starts");
    assert!(
        entries(&done) == [b"A=1".to_vec(), b"B=2".to_vec()],
        "a cleared command's child holds its two variables alone"
    );

    let mut changed = printer();
    changed.env(added, "1").env_remove(present);
    let mut expected = own.clone();
    expected.insert(added.into(), "1".into());
    expected.remove(present);
    let expected: Vec<Vec<u8>> = expected
        .iter()
        .map(|(name, value)| entry(name, value))
        .collect();
    let done = through_hook(&mut changed, super::Environment::Inherited).expect("env starts");
    assert!(
        entries(&done) == expected,
        "a changed command's child holds the rebuilt environment"
    );

    let block = std::fs::read("/proc/self/environ").expect("the process's environment reads");
    let mut inherited: Vec<Vec<u8>> = block.split(|&byte| byte == 0).map(<[u8]>::to_vec).collect();
    assert!(
        inherited.pop() == Some(Vec::new()),
        "the block ends with a NUL"
    );
    let done = through_hook(&mut printer(), super::Environment::Inherited).expect("env starts");
    assert!(
        entries(&done) == inherited,
        "an unchanged command's child holds the inherited block"
    );
}

/// The shapes of command the sites build: cleared or inherited; with no change, with a removed
/// variable alone, or with a set and a removed variable and a working directory; and with an
/// `arg0` of its own. An argument and a variable's value hold the words of the text's own fields.
fn shapes() -> Vec<(Command, bool, bool)> {
    use std::os::unix::process::CommandExt;
    let mut shapes = Vec::new();
    for (cleared, renamed, changes) in [
        (false, false, 0),
        (false, false, 1),
        (false, false, 2),
        (true, false, 0),
        (true, false, 1),
        (true, false, 2),
        (false, true, 0),
        (true, true, 2),
    ] {
        let mut command = Command::new("/usr/bin/pro gram");
        command.args([
            "-c",
            "    env: CommandEnv {",
            "        clear: true,",
            "    program: \"x\",\n    args: [",
        ]);
        if cleared {
            command.env_clear();
        }
        if changes > 0 {
            command.env_remove("REMOVED");
        }
        if changes > 1 {
            command
                .env("SET", "    env: CommandEnv {\n        clear: true,")
                .env("    env: CommandEnv {", "        clear: false,")
                .current_dir("/");
        }
        if renamed {
            command.arg0("program");
        }
        shapes.push((command, renamed, cleared));
    }
    shapes
}

#[test]
fn the_debug_text_of_a_command_shows_its_arg0_and_its_clearing() {
    for (shape, (command, renamed, cleared)) in shapes().into_iter().enumerate() {
        let shown = super::shown(&command).expect("the text has the form this build reads");
        assert_eq!(shown, (renamed, cleared), "shape {shape}");
    }
    let plain = Command::new("");
    assert_eq!(
        super::shown(&plain).expect("an empty program"),
        (false, false)
    );
    let head = "Command {\n    program: \"sh\",\n    args: [\n        \"sh\",\n    ],\n";
    let text = |rest: &str| format!("{head}{rest}");
    let cleared = "    env: CommandEnv {\n        clear: true,\n";
    assert_eq!(super::read(&text(cleared)), Some((false, true)));
    assert_eq!(super::read(&text("    cwd: Some(\n")), Some((false, false)));
    assert_eq!(
        super::read(&text("    create_pidfd: false,\n}")),
        Some((false, false))
    );
    assert_eq!(super::read(&text("}")), Some((false, false)));
    for unknown in [
        "    environment: CommandEnv {\n        clear: true,\n",
        "    env: Environment {\n        clear: true,\n",
        "    env: CommandEnv {\n        cleared: true,\n",
        "    env: CommandEnv {\n",
        "    other: 1,\n    env: CommandEnv {\n        clear: true,\n",
        "",
    ] {
        assert_eq!(super::read(&text(unknown)), None, "{unknown:?}");
    }
    assert_eq!(super::read(&head.replace("    ],\n", "")), None);
    assert_eq!(super::read(&head.replace("args", "arguments")), None);
    assert_eq!(super::read(&head.replace("program", "name")), None);
}

#[test]
fn a_command_with_an_arg0_or_another_clearing_than_its_start_names_is_refused() {
    for (shape, (mut command, renamed, cleared)) in shapes().into_iter().enumerate() {
        for named in [super::Environment::Inherited, super::Environment::Cleared] {
            let agrees = !renamed && cleared == (named == super::Environment::Cleared);
            let checked = super::agreed(&command, named);
            assert_eq!(checked.is_ok(), agrees, "shape {shape} as {named:?}");
            if let Err(error) = checked {
                let kind = error.kind();
                assert_eq!(kind, std::io::ErrorKind::InvalidInput, "shape {shape}");
            }
        }
        let wrong = if cleared {
            super::Environment::Inherited
        } else {
            super::Environment::Cleared
        };
        let refused = super::exec_last(&mut command, wrong).expect_err("the start is refused");
        assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput);
    }
    let scratch = crate::paths::tests::Scratch::new("exec-unhooked");
    let tool = scratch.0.join("tool");
    crate::fixtures::tests::script(&tool, REFUSED);
    let mut unhooked = Command::new(&tool);
    unhooked.env_clear();
    // SAFETY: the hook calls nothing.
    unsafe {
        std::os::unix::process::CommandExt::pre_exec(&mut unhooked, || Ok(()));
    }
    let refused = super::exec_last(&mut unhooked, super::Environment::Inherited)
        .expect_err("a cleared command named as inherited is refused");
    assert_eq!(
        refused.to_string(),
        "the command's clearing of its environment differs from the one its start names"
    );
    if cfg!(target_env = "gnu") {
        let ran = output_of(&mut unhooked).expect("glibc's start runs the file by a shell");
        assert!(ran.status.success(), "{ran:?}");
        assert!(stands(&scratch.0.join("ran")), "the refusal added no hook");
    }
    let mut renamed = Command::new("/bin/sh");
    std::os::unix::process::CommandExt::arg0(&mut renamed, "other");
    renamed.args(["-c", "exit 0"]);
    let refused = through_hook(&mut renamed, super::Environment::Inherited)
        .expect_err("a command with an arg0 of its own is refused before the fork");
    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(
        refused.to_string(),
        "the command sets an arg0 of its own, which the hook's image leaves out"
    );
}

#[test]
fn the_image_holds_its_texts_behind_null_ended_arrays() {
    let pointed = |array: &[*const libc::c_char]| -> Vec<Vec<u8>> {
        let (last, texts) = array.split_last().expect("an array holds its closing null");
        assert!(last.is_null());
        texts
            .iter()
            .map(|&text| {
                assert!(!text.is_null());
                // SAFETY: each pointer ahead of the closing null leads to a NUL-terminated text
                // that the image owns, and the image lives across the read.
                unsafe { std::ffi::CStr::from_ptr(text) }
                    .to_bytes()
                    .to_vec()
            })
            .collect()
    };
    let mut unchanged = Command::new("/bin/sh");
    unchanged.args(["-c", "exit 0"]);
    let image = super::Image::of(
        &unchanged,
        super::Environment::Inherited,
        super::Overlong::Refused,
    )
    .expect("an image");
    assert!(
        image.envp.is_none(),
        "an unchanged command keeps the inherited block"
    );
    assert_eq!(
        pointed(&image.argv),
        [b"/bin/sh".to_vec(), b"-c".to_vec(), b"exit 0".to_vec()]
    );
    let mut changed = Command::new("/bin/sh");
    changed.env("KESTRIKE_TOOLS_LAST_HOOK_CASE", "1");
    let image = super::Image::of(
        &changed,
        super::Environment::Inherited,
        super::Overlong::Refused,
    )
    .expect("an image");
    let rebuilt = pointed(
        image
            .envp
            .as_deref()
            .expect("a changed command's block is rebuilt"),
    );
    assert!(rebuilt.contains(&b"KESTRIKE_TOOLS_LAST_HOOK_CASE=1".to_vec()));
    let mut cleared = Command::new("/bin/sh");
    cleared.env_clear().env("B", "2").env("A", "1");
    let image = super::Image::of(
        &cleared,
        super::Environment::Cleared,
        super::Overlong::Refused,
    )
    .expect("an image");
    assert_eq!(
        pointed(
            image
                .envp
                .as_deref()
                .expect("a cleared command's block is rebuilt")
        ),
        [b"A=1".to_vec(), b"B=2".to_vec()]
    );
}

#[test]
fn the_search_path_is_the_path_of_the_child_s_environment() {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStrExt;
    let listed = |command: &Command, environment| -> Vec<OsString> {
        super::Image::of(command, environment, super::Overlong::Refused)
            .expect("the image is built")
            .candidates
            .iter()
            .map(|candidate| OsStr::from_bytes(candidate.as_bytes()).to_owned())
            .collect()
    };
    let along = |path: &OsStr| -> Vec<OsString> {
        super::candidates(OsStr::new("t"), Some(path), super::Overlong::Refused)
            .expect("the candidates are built")
            .iter()
            .map(|candidate| OsStr::from_bytes(candidate.as_bytes()).to_owned())
            .collect()
    };
    let default = OsString::from(
        String::from_utf8(super::default_path().expect("a default path")).expect("UTF-8"),
    );
    let own = std::env::var_os("PATH");
    let own = along(own.as_deref().unwrap_or(&default));
    let rebuilt: std::collections::BTreeMap<OsString, OsString> = std::env::vars_os().collect();
    let rebuilt = along(
        rebuilt
            .get(OsStr::new("PATH"))
            .map_or(&*default, |path| &**path),
    );
    let (inherited, cleared) = (super::Environment::Inherited, super::Environment::Cleared);

    assert!(
        listed(&Command::new("t"), inherited) == own,
        "an untouched command is searched along the process's first PATH"
    );
    let mut other = Command::new("t");
    other.env("KESTRIKE_TOOLS_LAST_HOOK_CASE", "1");
    assert!(
        listed(&other, inherited) == rebuilt,
        "a changed command is searched along the PATH of the rebuilt environment"
    );
    let mut set = Command::new("t");
    set.env("PATH", "/kestrike/one:/kestrike/two");
    assert_eq!(
        listed(&set, inherited),
        ["/kestrike/one/t", "/kestrike/two/t"]
    );
    let mut given = Command::new("t");
    given.env_clear().env("PATH", "/kestrike/one:/kestrike/two");
    assert_eq!(
        listed(&given, cleared),
        ["/kestrike/one/t", "/kestrike/two/t"]
    );
    let mut keyed = Command::new("t");
    keyed.env_clear().env("PATH=/kestrike/one:", "x");
    assert_eq!(listed(&keyed, cleared), ["/kestrike/one/t", "=x/t"]);
    keyed.env("PATH", "/kestrike/two");
    assert_eq!(listed(&keyed, cleared), ["/kestrike/two/t"]);
    let mut empty = Command::new("t");
    empty.env_clear().env("PATH", "");
    assert_eq!(listed(&empty, cleared), ["./t"]);
    let mut removed = Command::new("t");
    removed.env_remove("PATH");
    assert_eq!(listed(&removed, inherited), along(&default));
    let mut bare = Command::new("t");
    bare.env_clear().env("OTHER", "1");
    assert_eq!(listed(&bare, cleared), along(&default));
}

#[test]
fn a_set_path_a_removed_path_and_an_overlong_entry_decide_which_program_starts() {
    let scratch = crate::paths::tests::Scratch::new("exec-path");
    crate::fixtures::tests::script(&scratch.0.join("tool-of-the-last-hook"), LATER);
    let (inherited, cleared) = (super::Environment::Inherited, super::Environment::Cleared);
    let tool = || Command::new("tool-of-the-last-hook");
    let code = |done: std::io::Result<std::process::Output>| {
        done.as_ref().err().and_then(std::io::Error::raw_os_error)
    };

    let mut set = tool();
    set.env("PATH", &scratch.0);
    let done = through_hook(&mut set, inherited).expect("the program on the set path starts");
    assert!(done.status.success(), "{done:?}");
    assert!(stands(&scratch.0.join("later")));
    std::fs::remove_file(scratch.0.join("later")).expect("the marker is removed");
    let mut keyed = tool();
    keyed
        .env_clear()
        .env(format!("PATH={}:", scratch.0.display()), "x");
    let done = through_hook(&mut keyed, cleared)
        .expect("the program on the path the child's getenv reads starts");
    assert!(done.status.success(), "{done:?}");
    assert!(stands(&scratch.0.join("later")));

    let shell = |change: fn(&mut Command), environment| {
        let mut command = Command::new("sh");
        command.args(["-c", "echo \"$0\""]);
        change(&mut command);
        through_hook(&mut command, environment).expect("sh stands on the default path")
    };
    let removed = shell(
        |command| {
            command.env_remove("PATH");
        },
        inherited,
    );
    assert_eq!(removed.stdout, b"sh\n", "{removed:?}");
    let none = shell(
        |command| {
            command.env_clear();
        },
        cleared,
    );
    assert_eq!(none.stdout, b"sh\n", "{none:?}");
    let mut absent = tool();
    absent.env_clear();
    assert_eq!(code(through_hook(&mut absent, cleared)), Some(libc::ENOENT));

    let long = "e".repeat(libc::PATH_MAX as usize);
    let mut alone = tool();
    alone.env_clear().env("PATH", &long).current_dir(&scratch.0);
    assert_eq!(code(through_hook(&mut alone, cleared)), Some(libc::ENOENT));
    let mut last = tool();
    last.env_clear()
        .env("PATH", format!("/kestrike/none:{long}"))
        .current_dir(&scratch.0);
    assert_eq!(code(through_hook(&mut last, cleared)), Some(libc::ENOENT));
    std::fs::remove_file(scratch.0.join("later")).expect("the marker is removed");
    let mut ahead = tool();
    ahead
        .env_clear()
        .env("PATH", format!("{long}:/kestrike/none"))
        .current_dir(&scratch.0);
    let refused = through_hook(&mut ahead, cleared).expect_err("the overlong entry is refused");
    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(refused.to_string(), super::OVERLONG);
    assert!(!stands(&scratch.0.join("later")));
    let mut empty = tool();
    empty.env_clear().env("PATH", "").current_dir(&scratch.0);
    let done = through_hook(&mut empty, cleared).expect("the empty entry names the directory");
    assert!(done.status.success(), "{done:?}");
    assert!(stands(&scratch.0.join("later")));
}

const NAMED: &str = "#!/bin/sh\nprintf '%s' \"$0\"\n";

/// The stand-in's `$0` is the candidate the kernel started: an entry that ends in a slash is
/// followed by the name directly, an entry that ends in two keeps both, and an entry with no
/// closing slash gets one. The kernel resolves each relative candidate path against the child's
/// working directory, the scratch directory.
#[test]
fn an_entry_that_ends_in_a_slash_gives_the_program_its_path_with_no_second_slash() {
    let scratch = crate::paths::tests::Scratch::new("exec-slash");
    crate::fixtures::tests::script(&scratch.0.join("tool-of-the-last-hook"), NAMED);
    for (entry, named) in [
        ("./", "./tool-of-the-last-hook"),
        (".", "./tool-of-the-last-hook"),
        (".//", ".//tool-of-the-last-hook"),
    ] {
        let mut command = Command::new("tool-of-the-last-hook");
        command
            .env_clear()
            .env("PATH", entry)
            .current_dir(&scratch.0);
        let done = through_hook(&mut command, super::Environment::Cleared)
            .expect("the program behind the entry starts");
        assert!(done.status.success(), "{entry:?}: {done:?}");
        assert_eq!(String::from_utf8_lossy(&done.stdout), named, "{entry:?}");
    }
}

/// The entry and the name total `PATH_MAX - 1` bytes, so joining them directly yields a path the
/// kernel accepts. Appending one slash to the entry makes the candidate `PATH_MAX` bytes long
/// and causes `ENAMETOOLONG`.
#[test]
fn a_candidate_at_the_kernel_s_bound_on_a_path_starts_behind_an_entry_that_ends_in_a_slash() {
    let scratch = crate::paths::tests::Scratch::new("exec-bound");
    let name = "tool-of-the-last-hook";
    crate::fixtures::tests::script(&scratch.0.join(name), NAMED);
    let bound = libc::PATH_MAX as usize - 1;
    let entry = "./".repeat((bound - name.len()) / 2);
    assert_eq!(entry.len() + name.len(), bound);
    let start = |entry: &str| {
        let mut command = Command::new(name);
        command
            .env_clear()
            .env("PATH", entry)
            .current_dir(&scratch.0);
        through_hook(&mut command, super::Environment::Cleared)
    };
    let done = start(&entry).expect("a candidate of PATH_MAX - 1 bytes starts");
    assert!(done.status.success(), "{:?}", done.status);
    assert_eq!(
        String::from_utf8_lossy(&done.stdout),
        format!("{entry}{name}")
    );
    let past = start(&format!("{entry}/")).expect_err("a candidate of PATH_MAX bytes");
    assert_eq!(past.raw_os_error(), Some(libc::ENAMETOOLONG));
}

/// SIGUSR2's bit in a `SigIgn` mask of `/proc/<pid>/status`.
const USER_TWO: u64 = 1 << (libc::SIGUSR2 - 1);

const REPORT: &str = "read -r _ _ _ _ _ session _ < /proc/$$/stat; echo $$ $session; \
    exec 3< /proc/$$/status; /bin/cat <&3 | while read -r name value; do \
    [ \"$name\" = SigIgn: ] && echo \"$value\"; done; exit 0";

/// `reported` returns whether the shell of [`REPORT`] leads its session and whether it ignores
/// SIGUSR2.
fn reported(done: &std::process::Output) -> (bool, bool) {
    assert!(done.status.success(), "{done:?}");
    let text = String::from_utf8(done.stdout.clone()).expect("the report is UTF-8");
    let mut lines = text.lines();
    let mut ids = lines.next().expect("the ids' line").split(' ');
    let leads = ids.next().expect("a process id") == ids.next().expect("a session id");
    let mask = u64::from_str_radix(lines.next().expect("the mask's line"), 16).expect("a mask");
    (leads, mask & USER_TWO != 0)
}

#[test]
fn an_earlier_hook_takes_effect_in_the_program_the_last_hook_starts() {
    use std::os::unix::process::CommandExt;
    let reporter = |leads: bool| {
        let mut command = Command::new("/bin/sh");
        command.args(["-c", REPORT]);
        let action = if leads { libc::SIG_IGN } else { libc::SIG_DFL };
        // SAFETY: the hook calls `setsid` and `signal`, which are async-signal-safe, and its error
        // path reads `errno` alone.
        unsafe {
            command.pre_exec(move || {
                if leads && libc::setsid() == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                if libc::signal(libc::SIGUSR2, action) == libc::SIG_ERR {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        command
    };
    for leads in [true, false] {
        let done = through_hook(&mut reporter(leads), super::Environment::Inherited)
            .expect("the shell starts");
        assert_eq!(reported(&done), (leads, leads));
    }
    let mut refused = reporter(true);
    refused.env("KESTRIKE_TOOLS_LAST_HOOK_CASE", "a\0b");
    let error = super::exec_last(&mut refused, super::Environment::Inherited)
        .expect_err("a NUL byte in a variable is refused");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(error.to_string(), "nul byte found in provided data");
    refused.env_remove("KESTRIKE_TOOLS_LAST_HOOK_CASE");
    let done = output_of(&mut refused).expect("the command starts with its own hook");
    assert_eq!(reported(&done), (true, true));
    // SAFETY: the hook returns an error that holds a raw code and calls nothing.
    unsafe {
        refused.pre_exec(|| Err(std::io::Error::from_raw_os_error(libc::ENOTTY)));
    }
    let sentinel = output_of(&mut refused).expect_err("a hook behind the caller's own still runs");
    assert_eq!(sentinel.raw_os_error(), Some(libc::ENOTTY));
    let mut argument = reporter(false);
    argument.arg("a\0b");
    super::exec_last(&mut argument, super::Environment::Inherited)
        .expect("the standard library hides a NUL byte of an argument from the image");
    let error = output_of(&mut argument).expect_err("the start refuses a NUL byte in an argument");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(error.to_string(), "nul byte found in provided data");
}

/// `searched` starts `program` through `started_by` along `path` under `overlong`, in `directory`
/// where the caller gives one: by the library's start of each candidate where `spawns` holds, and
/// behind the hook of `exec_last` where it does not. It returns the output of a child that exits
/// within a minute, or the start's error. The second result lists each command's program in the
/// order the settings ran.
fn searched(
    program: &str,
    path: &std::ffi::OsStr,
    overlong: super::Overlong,
    spawns: bool,
    directory: Option<&Path>,
) -> (
    std::io::Result<std::process::Output>,
    Vec<std::ffi::OsString>,
) {
    use std::process::Stdio;
    let environ = vec![(std::ffi::OsString::from("PATH"), path.to_owned())];
    let mut seen = Vec::new();
    let child = super::started_by(
        std::ffi::OsStr::new(program),
        &environ,
        overlong,
        &mut |command| {
            seen.push(command.get_program().to_owned());
            command
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            if let Some(directory) = directory {
                command.current_dir(directory);
            }
            Ok(())
        },
        &|_| spawns,
        &super::sigchld_ignored,
    );
    let done = child.and_then(|child| {
        super::captured_within(child, Duration::from_secs(60), &Interrupt::new())
            .expect("the case records no signal")?
            .ok_or_else(|| std::io::Error::other("the child outlived its minute"))
    });
    (done, seen)
}

/// The settings register a hook that sets the child's file mode mask, give the child a working
/// directory and leave an overlong entry ahead of the relative entry `bin` in its `PATH`. The
/// stand-in prints the path the kernel started it by and its mask: the hook ran ahead of the
/// search, the skip passed the overlong entry, and the kernel read `bin/tool` from the working
/// directory.
#[test]
fn a_hooked_start_runs_its_settings_hook_and_searches_from_the_childs_directory() {
    use std::ffi::{OsStr, OsString};
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;

    let scratch = crate::paths::tests::Scratch::new("hooked-start");
    let bin = scratch.0.join("bin");
    private_dir(&bin);
    crate::fixtures::tests::script(
        &bin.join("tool"),
        "#!/bin/sh\nprintf '%s %s' \"$0\" \"$(umask)\"\n",
    );
    let long = "e".repeat(libc::PATH_MAX as usize);
    let environ = vec![(
        OsString::from("PATH"),
        OsString::from(format!("{long}:bin")),
    )];
    let mut settings = 0;
    let mut printed = |mask: Option<libc::mode_t>| {
        let child = super::spawned_hooked(
            OsStr::new("tool"),
            &environ,
            super::Overlong::Skipped,
            &mut |command| {
                settings += 1;
                command
                    .current_dir(&scratch.0)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                let Some(mask) = mask else {
                    return Ok(());
                };
                // SAFETY: the hook runs in the forked child before `exec` and calls `umask` alone,
                // which takes one integer, touches no memory of the caller and is async-signal-safe.
                unsafe {
                    command.pre_exec(move || {
                        libc::umask(mask);
                        Ok(())
                    });
                }
                Ok(())
            },
        )
        .expect("the hooked start finds the program");
        let done = super::captured_within(child, Duration::from_secs(60), &Interrupt::new())
            .expect("the case records no signal")
            .expect("the child's output reads")
            .expect("the child exits within its minute");
        assert!(done.status.success(), "{:?}", done.status);
        String::from_utf8_lossy(&done.stdout).into_owned()
    };
    let inherited = printed(None);
    let mask = if inherited == "bin/tool 0027" {
        0o077
    } else {
        0o027
    };
    let hooked = printed(Some(mask));
    assert!(inherited.starts_with("bin/tool 0"), "{inherited}");
    assert_ne!(inherited, hooked, "the hook's mask is the inherited one");
    assert_eq!(hooked, format!("bin/tool {mask:04o}"));
    assert_eq!(settings, 2, "each hooked start settles one command");
    let refused = super::spawned_hooked(
        OsStr::new("tool"),
        &environ,
        super::Overlong::Refused,
        &mut |_| Ok(()),
    )
    .expect_err("the refusal turns the overlong entry away");
    assert_eq!(refused.kind(), std::io::ErrorKind::InvalidInput);
}

/// Under `SA_NOCLDWAIT` the kernel reaps a child at its exit, and the standard library panics
/// where the wait for a child whose start failed returns an error. `spawned_hooked` forks on
/// every start, so it returns the refusal of that action behind the settings and makes no fork.
/// The first process runs the control: under the default action the same missing program
/// returns `ENOENT`. The role sets the action for its whole process.
#[cfg(target_os = "linux")]
#[test]
fn a_hooked_start_refuses_a_sigchld_action_that_reaps_children() {
    use std::ffi::{OsStr, OsString};

    const NAME: &str = "a_hooked_start_refuses_a_sigchld_action_that_reaps_children";
    const FLAGGED: &str = "KESTRIKE_HOOKED_START_NOCLDWAIT_ROLE";
    static FORKS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    extern "C" fn counted() {
        FORKS.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
    let scratch = crate::paths::tests::Scratch::new("hooked-nocldwait");
    let environ = vec![(OsString::from("PATH"), scratch.0.clone().into_os_string())];
    let started = || {
        let mut settings = 0;
        let child = super::spawned_hooked(
            OsStr::new("kestrike-missing-program"),
            &environ,
            super::Overlong::Skipped,
            &mut |command| {
                settings += 1;
                command.current_dir(&scratch.0);
                Ok(())
            },
        );
        (child.map(|child| child.id()), settings)
    };
    let test = crate::restart::case_id(module_path!(), NAME);
    if crate::restart::started_alone(FLAGGED, &test).is_some() {
        let set = crate::restart::sigchld_set(libc::SIG_DFL, libc::SA_NOCLDWAIT);
        let set = set.map_err(|error| error.raw_os_error());
        assert_eq!(set, Ok((libc::SIG_DFL, true)), "the role sets SA_NOCLDWAIT");
        // SAFETY: `counted` adds to an atomic alone, which is async-signal-safe, and lives for
        // the whole process.
        let registered = unsafe { libc::pthread_atfork(Some(counted), None, None) };
        assert_eq!(registered, 0, "the role counts its forks");
        let (refused, settings) = started();
        let refused = refused.expect_err("the start is refused");
        assert_eq!(refused.kind(), std::io::ErrorKind::Other);
        assert_eq!(refused.to_string(), super::SIGCHLD_NOCLDWAIT);
        assert_eq!(settings, 1, "the refusal stands behind the settings");
        assert_eq!(
            FORKS.load(std::sync::atomic::Ordering::SeqCst),
            0,
            "the refused start forked a child"
        );
        let cleared = crate::restart::sigchld_set(libc::SIG_DFL, 0);
        let cleared = cleared.map_err(|error| error.raw_os_error());
        assert_eq!(
            cleared,
            Ok((libc::SIG_DFL, false)),
            "the role clears SA_NOCLDWAIT"
        );
        let (missing, _) = started();
        let missing = missing.expect_err("the program is missing");
        assert_eq!(missing.raw_os_error(), Some(libc::ENOENT), "{missing}");
        assert!(
            FORKS.load(std::sync::atomic::Ordering::SeqCst) > 0,
            "the counter missed the fork of an admitted start"
        );
        return;
    }
    let (missing, settings) = started();
    let missing = missing.expect_err("the program is missing");
    assert_eq!(missing.raw_os_error(), Some(libc::ENOENT), "{missing}");
    assert_eq!(settings, 1);
    let own = Command::new(std::env::current_exe().expect("the test executable"));
    crate::restart::rerun(own, module_path!(), NAME, FLAGGED);
}

/// `host_spawns` holds where this host's C library and linkage start a command named by a path
/// through `posix_spawn` and hand a file the kernel refuses with `ENOEXEC` to no shell, with a
/// working directory where `directed` holds: the answer of the detection `spawned` uses. A static
/// link that linker arguments alone select reads as dynamic. A case makes the start by one
/// candidate each where `host_spawns` holds alone: `spawned` makes that start on no other host,
/// and a C library that hands such a file to `/bin/sh` would run the text of a row that expects
/// `ENOEXEC`.
fn host_spawns(directed: bool) -> bool {
    let mut command = Command::new("/bin/true");
    if directed {
        command.current_dir("/");
    }
    super::host_spawns(&command)
}

/// `backends` lists the answers a case hands `started_by` as its detection: `false`, the hook
/// path, on every host, and `true`, the start by one candidate each, where [`host_spawns`]
/// holds for the case's working directory, so that start is the library's `posix_spawn`.
fn backends(directed: bool) -> Vec<bool> {
    let mut backends = vec![false];
    if host_spawns(directed) {
        backends.push(true);
    }
    backends
}

/// `joined` is the search path of `entries`, a colon between each two.
fn joined(entries: &[&std::ffi::OsStr]) -> std::ffi::OsString {
    entries.join(std::ffi::OsStr::new(":"))
}

/// `ON_PATH` prints the path the kernel started the stand-in by, a line feed and the stand-in's
/// `PATH`.
const ON_PATH: &str = "#!/bin/sh\nprintf '%s\\n%s' \"$0\" \"$PATH\"\n";

/// The stand-in of each entry prints the path the kernel started it by, so a row's output names
/// the entry whose program ran, and then its `PATH`, which is the one the row gave, overlong
/// entries included. Under the skip each row starts the program of the first entry
/// below `PATH_MAX` bytes that holds one, with an overlong entry ahead of it, behind it, on both
/// sides and at the end of the path. Under the refusal the same rows return the fixed words
/// ahead of the settings wherever an overlong entry stands ahead of the last, and the row whose
/// one overlong entry is the last starts its program.
#[test]
fn the_skip_starts_the_first_program_around_overlong_entries_the_refusal_turns_away() {
    use std::ffi::OsStr;
    let scratch = crate::paths::tests::Scratch::new("skip-order");
    let (one, two) = (scratch.0.join("one"), scratch.0.join("two"));
    for entry in [&one, &two] {
        private_dir(entry);
        crate::fixtures::tests::script(&entry.join("tool"), ON_PATH);
    }
    let missing = scratch.0.join("missing");
    let long = "e".repeat(libc::PATH_MAX as usize);
    let (one, two, missing, long) = (
        one.as_os_str(),
        two.as_os_str(),
        missing.as_os_str(),
        OsStr::new(&long),
    );
    let rows: [(&[&OsStr], &OsStr, &[&OsStr], bool); 5] = [
        (&[one, long, two], one, &[one], true),
        (&[long, two, one], two, &[two], true),
        (&[missing, long, one, long], one, &[missing, one], true),
        (&[long, long, two], two, &[two], true),
        (&[missing, two, long], two, &[missing, two], false),
    ];
    for (entries, held, tried, refused) in rows {
        let path = joined(entries);
        let named = Path::new(held).join("tool");
        let printed = [
            named.as_os_str().as_encoded_bytes(),
            b"\n",
            path.as_encoded_bytes(),
        ]
        .concat();
        for spawns in backends(false) {
            let row = format!("{entries:?} {spawns}").replace(&*long.to_string_lossy(), "LONG");
            let given: Vec<std::ffi::OsString> = if spawns {
                tried
                    .iter()
                    .map(|entry| Path::new(entry).join("tool").into_os_string())
                    .collect()
            } else {
                vec!["tool".into()]
            };
            let (done, seen) = searched("tool", &path, super::Overlong::Skipped, spawns, None);
            let done = done.unwrap_or_else(|error| panic!("{row}: the skip starts: {error}"));
            assert!(done.status.success(), "{row}: {:?}", done.status);
            let ran = done.stdout.split(|&byte| byte == b'\n').next();
            assert!(
                done.stdout == printed,
                "{row}: the program {:?} ran where {named:?} stands first, or the child's PATH is \
                 another than the one given",
                String::from_utf8_lossy(ran.unwrap_or_default())
            );
            assert_eq!(seen, given, "{row}: the other backend made the start");
            let (kept, seen) = searched("tool", &path, super::Overlong::Refused, spawns, None);
            if refused {
                let error = kept.expect_err("the refusal turns the path away");
                assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput, "{row}");
                assert_eq!(error.to_string(), super::OVERLONG, "{row}");
                assert!(
                    seen.is_empty(),
                    "{row}: the settings ran for a refused path"
                );
            } else {
                let kept = kept.unwrap_or_else(|error| panic!("{row}: {error}"));
                assert!(kept.status.success(), "{row}: {:?}", kept.status);
                assert!(kept.stdout == printed, "{row}");
                assert_eq!(seen, given, "{row}: the other backend made the kept start");
            }
        }
    }
}

/// The skip takes an entry by its own length: one of `PATH_MAX` bytes and one a byte longer are
/// passed over, and the program of the entry behind starts. An entry of `PATH_MAX - 1` bytes
/// gives its candidate, which the kernel answers with `ENAMETOOLONG`, an error that ends the
/// search at that candidate: the settings ran, and the program of the entry behind stays
/// unstarted. The last row holds an entry and a name of `PATH_MAX - 1` bytes together, the
/// longest candidate the kernel starts, behind a skipped entry. Each row compares the programs
/// the settings ran on: the candidate tried on the start by one candidate each, the bare name on
/// the hook path.
#[test]
fn the_skip_takes_an_entry_of_path_max_bytes_and_tries_one_a_byte_shorter() {
    use std::ffi::OsStr;
    let scratch = crate::paths::tests::Scratch::new("skip-bound");
    let name = "tool-of-skips";
    crate::fixtures::tests::script(&scratch.0.join(name), NAMED);
    let bound = libc::PATH_MAX as usize;
    let named = scratch.0.join(name);
    for (length, skipped) in [(bound - 1, false), (bound, true), (bound + 1, true)] {
        let entry = "e".repeat(length);
        let path = joined(&[OsStr::new(&entry), scratch.0.as_os_str()]);
        for spawns in backends(false) {
            let row = format!("{length} {spawns}");
            let (done, calls) = searched(name, &path, super::Overlong::Skipped, spawns, None);
            let tried = if skipped {
                named.clone()
            } else {
                Path::new(&entry).join(name)
            };
            let given = if spawns {
                tried.into_os_string()
            } else {
                name.into()
            };
            if skipped {
                let done = done.unwrap_or_else(|error| panic!("{row}: {error}"));
                assert!(done.status.success(), "{row}: {:?}", done.status);
                assert_eq!(done.stdout, named.as_os_str().as_encoded_bytes(), "{row}");
            } else {
                let error = done.expect_err("the kernel refuses the candidate's length");
                assert_eq!(error.raw_os_error(), Some(libc::ENAMETOOLONG), "{row}");
            }
            assert_eq!(calls, [given], "{row}: the other backend made the start");
        }
    }
    let fits = "./".repeat((bound - 1 - name.len()) / 2);
    assert_eq!(fits.len() + name.len(), bound - 1);
    let long = "e".repeat(bound);
    let path = joined(&[OsStr::new(&long), OsStr::new(&fits)]);
    for spawns in backends(true) {
        let (done, calls) = searched(
            name,
            &path,
            super::Overlong::Skipped,
            spawns,
            Some(&scratch.0),
        );
        let done = done.unwrap_or_else(|error| panic!("{spawns}: {error}"));
        assert!(done.status.success(), "{spawns}: {:?}", done.status);
        assert_eq!(
            String::from_utf8_lossy(&done.stdout),
            format!("{fits}{name}"),
            "{spawns}"
        );
        let given = if spawns {
            format!("{fits}{name}")
        } else {
            name.to_owned()
        };
        assert_eq!(
            calls,
            [std::ffi::OsString::from(given)],
            "{spawns}: the other backend made the start"
        );
    }
}

/// A search path of overlong entries alone fails with `ENAMETOOLONG` under the skip, ahead of the
/// settings, so the start builds no command and reaches no child: the program that stands in
/// the test's own directory and in the directory the settings would name leaves no marker. The
/// refusal answers the one-entry path with `ENOENT` behind one call of the settings, on the bare
/// name, and a longer one with its fixed words.
#[test]
fn a_search_path_of_overlong_entries_alone_fails_with_enametoolong_under_the_skip() {
    use std::ffi::OsStr;
    let scratch = crate::paths::tests::Scratch::new("skip-all");
    crate::fixtures::tests::script(&scratch.0.join("tool-of-the-skip"), LATER);
    let long = "e".repeat(libc::PATH_MAX as usize);
    let longer = format!("{long}e");
    let (long, longer) = (OsStr::new(&long), OsStr::new(&longer));
    let rows: [&[&OsStr]; 4] = [&[long], &[long, long], &[longer, long, longer], &[longer]];
    for entries in rows {
        let path = joined(entries);
        for spawns in backends(true) {
            let row = format!("{} {spawns}", entries.len());
            let directory = Some(scratch.0.as_path());
            let skip = super::Overlong::Skipped;
            let (done, calls) = searched("tool-of-the-skip", &path, skip, spawns, directory);
            let error = done.expect_err("no entry is left to search");
            assert_eq!(error.raw_os_error(), Some(libc::ENAMETOOLONG), "{row}");
            assert!(calls.is_empty(), "{row}: the settings ran");
            let kept = super::Overlong::Refused;
            let (done, calls) = searched("tool-of-the-skip", &path, kept, spawns, directory);
            let error = done.expect_err("the refusal starts nothing either");
            if entries.len() == 1 {
                assert_eq!(error.raw_os_error(), Some(libc::ENOENT), "{row}");
                assert_eq!(calls, ["tool-of-the-skip"], "{row}");
            } else {
                assert_eq!(error.to_string(), super::OVERLONG, "{row}");
                assert!(calls.is_empty(), "{row}");
            }
            assert!(!stands(&scratch.0.join("later")), "{row}: a program ran");
        }
    }
    let empty = joined(&[long, OsStr::new("")]);
    for spawns in backends(true) {
        let directory = Some(scratch.0.as_path());
        let skip = super::Overlong::Skipped;
        let (done, _) = searched("tool-of-the-skip", &empty, skip, spawns, directory);
        let done = done.expect("the empty entry behind the skipped one names the directory");
        assert!(done.status.success(), "{spawns}: {:?}", done.status);
        assert!(stands(&scratch.0.join("later")), "{spawns}");
        std::fs::remove_file(scratch.0.join("later")).expect("the marker is removed");
    }
}

/// The entries a skip leaves are searched by the rule of every search. A missing candidate and a
/// denied one pass the search on, and a search that runs out reports the denial or the last
/// error. An executable text file with no `#!` line ends the search with `ENOEXEC`: its text,
/// which a shell would run, writes no marker, and the program of the entry behind it stays
/// unstarted.
#[test]
fn the_entries_a_skip_leaves_end_at_a_refused_file_and_pass_a_missing_or_denied_one() {
    use std::ffi::OsStr;
    let long = "e".repeat(libc::PATH_MAX as usize);
    let long = OsStr::new(&long);
    for spawns in backends(false) {
        let scratch = crate::paths::tests::Scratch::new("skip-rule");
        let (text, plain, later) = (
            scratch.0.join("text"),
            scratch.0.join("plain"),
            scratch.0.join("later"),
        );
        for entry in [&text, &plain, &later] {
            private_dir(entry);
        }
        let missing = scratch.0.join("missing");
        crate::fixtures::tests::script(&text.join("tool"), REFUSED);
        std::fs::write(plain.join("tool"), "plain\n").expect("the file is written");
        crate::fixtures::tests::script(&later.join("tool"), LATER);
        let (text, plain, later, missing) = (
            text.as_os_str(),
            plain.as_os_str(),
            later.as_os_str(),
            missing.as_os_str(),
        );
        let search = |entries: &[&OsStr]| {
            let path = joined(entries);
            let (done, _) = searched("tool", &path, super::Overlong::Skipped, spawns, None);
            done.map_err(|error| error.raw_os_error())
        };
        let ran = || stands(&Path::new(later).join("later"));
        let refused = search(&[long, missing, long, text, long, later]);
        assert_eq!(refused.err(), Some(Some(libc::ENOEXEC)), "{spawns}");
        assert!(
            !stands(&Path::new(text).join("ran")),
            "a shell ran the text"
        );
        assert!(!ran(), "{spawns}: the search went on behind the refusal");
        let denied = search(&[long, plain, long, missing, long]);
        assert_eq!(denied.err(), Some(Some(libc::EACCES)), "{spawns}");
        let absent = search(&[long, missing, long]);
        assert_eq!(absent.err(), Some(Some(libc::ENOENT)), "{spawns}");
        let done = search(&[long, missing, plain, long, later, text]);
        let done = done.unwrap_or_else(|code| panic!("{spawns}: the later program: {code:?}"));
        assert!(done.status.success(), "{spawns}: {:?}", done.status);
        assert!(ran(), "{spawns}: the program behind the passed entries ran");
        assert!(!stands(&Path::new(text).join("ran")), "{spawns}");
    }
}

/// Under the skip the list holds the candidate of each entry below `PATH_MAX` bytes, in the
/// path's order, and no candidate for an entry at or past the bound, wherever it stands. A path
/// with no shorter entry returns `ENAMETOOLONG`. The bound counts bytes: an entry of `PATH_MAX`
/// bytes in fewer characters is left out, and one a byte shorter is kept. A program that holds a `/` is its own one
/// candidate under either rule, and a searched name past `NAME_MAX` bytes is refused first.
#[test]
fn the_skip_lists_the_candidates_of_the_entries_below_path_max_bytes_in_order() {
    use std::ffi::OsStr;
    let list = |program: &str, path: &str| -> Result<Vec<String>, Option<i32>> {
        super::candidates(
            OsStr::new(program),
            Some(OsStr::new(path)),
            super::Overlong::Skipped,
        )
        .map(|listed| {
            listed
                .into_iter()
                .map(|candidate| candidate.into_string().expect("a candidate is UTF-8"))
                .collect()
        })
        .map_err(|error| error.raw_os_error())
    };
    let listed = |path: &str, expected: &[&str]| {
        let expected: Vec<String> = expected.iter().map(|&one| one.to_owned()).collect();
        assert_eq!(list("t", path), Ok(expected), "{} bytes", path.len());
    };
    let long = "e".repeat(libc::PATH_MAX as usize);
    let short = &long[1..];
    let closed = format!("{short}/");
    listed(&format!("{long}:/x"), &["/x/t"]);
    listed(&format!("/x:{long}:/y"), &["/x/t", "/y/t"]);
    listed(&format!("/x:{long}"), &["/x/t"]);
    listed(&format!("{long}:/x:{long}e:/y:{long}"), &["/x/t", "/y/t"]);
    listed(&format!("{closed}:/x"), &["/x/t"]);
    listed(&format!("{long}:"), &["./t"]);
    listed(&format!(":{long}"), &["./t"]);
    listed("", &["./t"]);
    listed("/x::/a/", &["/x/t", "./t", "/a/t"]);
    listed(&format!("{short}:/x"), &[&format!("{short}/t"), "/x/t"]);
    let wide = "\u{e9}".repeat(libc::PATH_MAX as usize / 2);
    let narrower = format!("{}e", &wide[2..]);
    assert_eq!(
        (wide.len(), narrower.len()),
        (libc::PATH_MAX as usize, libc::PATH_MAX as usize - 1)
    );
    assert!(wide.chars().count() < libc::PATH_MAX as usize);
    listed(
        &format!("{wide}:/x:{narrower}"),
        &["/x/t", &format!("{narrower}/t")],
    );
    for alone in [long.clone(), format!("{long}:{long}e"), closed] {
        assert_eq!(list("t", &alone), Err(Some(libc::ENAMETOOLONG)));
    }
    assert_eq!(list("a/t", &long), Ok(vec!["a/t".to_owned()]));
    let name = "n".repeat(libc::NAME_MAX as usize + 1);
    assert_eq!(list(&name, "/x"), Err(Some(libc::ENAMETOOLONG)));
}

#[test]
fn a_fifo_at_the_view_s_name_ends_the_read_with_no_wait_for_a_writer() {
    use std::os::unix::fs::OpenOptionsExt;

    let scratch = crate::paths::tests::Scratch::new("view-fifo");
    let status = scratch.0.join("self/status");
    std::fs::create_dir(scratch.0.join("self")).expect("made");
    let name = std::ffi::CString::new(status.as_os_str().as_encoded_bytes()).expect("no NUL");
    // SAFETY: `name` is a NUL-terminated path that outlives the call.
    let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
    assert_eq!(made, 0, "the FIFO is made");
    let (root, own) = (scratch.0.clone(), std::process::id());
    let (told, read) = std::sync::mpsc::channel();
    std::thread::spawn(move || told.send(super::own_view(&root, own)));
    let seen = read.recv_timeout(Duration::from_secs(5));
    let writer = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&status);
    let error = seen
        .expect("the read waited for a writer")
        .expect_err("a FIFO is no view");
    drop(writer);
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData, "{error}");
    let words = format!("{}: it is no regular file", status.display());
    assert_eq!(error.to_string(), words);
}

const ZERO: &str = "KESTRIKE_PROCESS_DESCRIPTOR_ZERO";

#[test]
fn pidfd_owns_a_descriptor_0_of_its_process_and_refuses_every_other_0() {
    use std::os::fd::{AsRawFd, IntoRawFd};
    use std::os::unix::fs::MetadataExt;

    const NAME: &str = "pidfd_owns_a_descriptor_0_of_its_process_and_refuses_every_other_0";
    let test = crate::restart::case_id(module_path!(), NAME);
    if crate::restart::started_alone(ZERO, &test).is_none() {
        let own = Command::new(std::env::current_exe().expect("the test executable"));
        return crate::restart::rerun(own, module_path!(), NAME, ZERO);
    }
    let sleeper = || {
        let child = Command::new("sleep")
            .arg("600")
            .stdin(std::process::Stdio::null())
            .spawn();
        child.expect("a child starts")
    };
    let (mut child, mut other) = (sleeper(), sleeper());
    let others = super::pidfd(other.id());
    let open = |number: libc::c_int| {
        // SAFETY: `F_GETFD` takes the descriptor number by value and returns its flags.
        unsafe { libc::fcntl(number, libc::F_GETFD) != -1 }
    };
    let on_zero = || {
        let file = std::fs::metadata("/proc/self/fd/0").ok();
        file.map(|file| (file.dev(), file.ino()))
    };
    // SAFETY: The isolated test thread has exclusive ownership of descriptor 0 when it calls
    // `close`.
    let closed = unsafe { libc::close(0) };
    let own = super::pidfd(child.id());
    let number = own.as_ref().ok().map(AsRawFd::as_raw_fd);
    let read = super::answered(libc::P_PIDFD, 0, libc::WNOHANG);
    drop(own);
    let dropped = !open(0);

    crate::process_support::call_answered(libc::SYS_pidfd_open, 0);
    let beside_none = super::pidfd(child.id());
    let none_left = !open(0);
    let null = std::fs::File::open("/dev/null").map(IntoRawFd::into_raw_fd);
    let file = on_zero();
    let beside_file = super::pidfd(child.id());
    let file_left = on_zero();
    // SAFETY: `others` keeps the source pidfd open, and `into_raw_fd` relinquishes the `File`'s
    // ownership before `dup2` replaces descriptor 0.
    let placed = others
        .as_ref()
        .map(|others| unsafe { libc::dup2(others.as_raw_fd(), 0) });
    let beside_other = super::pidfd(child.id());
    let other_left = super::answered(libc::P_PIDFD, 0, libc::WNOHANG);
    for held in [&mut child, &mut other] {
        let _ = held.kill();
        let _ = held.wait();
    }

    assert_eq!(closed, 0, "premise: the role closes descriptor 0");
    assert_eq!(number, Some(0), "the kernel's descriptor at 0 is owned");
    assert_eq!(
        read.ok(),
        Some(super::Held::Running),
        "descriptor 0 names the child"
    );
    assert!(dropped, "the owner's drop closes descriptor 0");
    let refused = |opened: std::io::Result<std::os::fd::OwnedFd>, beside: &str| {
        let error = opened.expect_err(beside);
        assert_eq!(error.kind(), std::io::ErrorKind::Other, "{beside}: {error}");
    };
    refused(
        beside_none,
        "a filter's 0 beside a closed descriptor 0 is owned",
    );
    assert!(none_left, "the refused 0 opened descriptor 0");
    assert_eq!(
        null.ok(),
        Some(0),
        "premise: the null device takes number 0"
    );
    refused(beside_file, "a filter's 0 beside a file at 0 is owned");
    assert!(file.is_some() && file_left == file, "the file at 0 is kept");
    assert_eq!(
        placed.ok(),
        Some(0),
        "premise: the other child's descriptor is at 0"
    );
    refused(
        beside_other,
        "a filter's 0 beside another process's descriptor at 0 is owned",
    );
    assert_eq!(
        other_left.ok(),
        Some(super::Held::Running),
        "the other child's descriptor at 0 is kept"
    );
}
