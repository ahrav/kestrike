//! The cases of a cancelled push: a signal to the tool's process while `git worktree add` runs or after it
//! exited while its group holds a stream, while a check and its child run, twice in a row, after one
//! check's leader ended, during a ref line's reads, the guard, a scan and the removal. A case signals once
//! a stand-in has written its file or from a wrapper of Git that signals the tool itself, and waits for the
//! end of the check's process group against [`LIMIT`](super::push::LIMIT) after the tool exits.

use std::fs;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Stdio;
use std::time::Instant;

use super::chaos_checks::{CONTRACT_CHECK, JUDGES_RUN, contract, contract_command};
#[cfg(target_os = "linux")]
use super::chaos_checks::{HOST_STOP_CASES, HOST_STOP_RUN};
use super::push::last_announced;
use super::push::{
    Fixture, LIMIT, alive, executable, finished, group_ended, process_id, signal, signal_tool,
    spawn_with_input, waited, which,
};
#[cfg(target_os = "linux")]
use super::push::{Tool, filled};
#[cfg(target_os = "linux")]
use crate::chaos_receipt_replay::streams::{
    reopened, sleeps_and_wakes, status_flags, waits_on_a_second_open,
};

/// `announced` is the line the tool prints before it starts the command `check` at `head`.
fn announced(head: &str, check: &str) -> String {
    format!("pre-push: {}: {check}\n", &head[..12])
}

/// `first` is the contract check's command, the first check of a tip of [`hanging`].
fn first() -> String {
    contract_command()
}

/// `second` is the command of the judges' cases, the second check of a tip of [`hanging`].
fn second() -> String {
    JUDGES_RUN.to_owned()
}

/// `scanned` is the scan's announcement of the range from `base` to `head`.
fn scanned(head: &str, base: &str) -> String {
    format!(
        "pre-push: {}: tool.sh scan-weakened-tests --base {}\n",
        &head[..12],
        &base[..12]
    )
}

fn swept(sent: &[&str]) -> String {
    sent.iter()
        .map(|commit| {
            format!(
                "pre-push: {}: tool.sh scan-research-artifacts\n",
                &commit[..12]
            )
        })
        .collect()
}

/// `hold_removal` holds `git worktree remove` until `.release` appears or ten seconds pass, after it logs
/// `leader-alive` where the check's leader still runs and then `remove` to the `.git` log.
fn hold_removal(fx: &Fixture) {
    fx.wrap_git_around(
        "if [ \"$1 $2\" = 'worktree remove' ]; then\n\
         \x20 leader=\"$(cat \"$STUB_LOG.leader\")\"\n\
         \x20 if kill -0 \"$leader\" 2>/dev/null && [ \"$(cut -d' ' -f3 \"/proc/$leader/stat\" 2>/dev/null)\" != Z ]; then echo leader-alive >> \"$STUB_LOG.git\"; fi\n\
         \x20 printf 'remove\\n' >> \"$STUB_LOG.git\"\n\
         \x20 n=0\n\
         \x20 while [ ! -e \"$STUB_LOG.release\" ] && [ \"$n\" -lt 1000 ]; do sleep 0.01; n=$((n + 1)); done\n\
         \x20 if [ ! -e \"$STUB_LOG.release\" ]; then printf 'expired\\n' >> \"$STUB_LOG.git\"; fi\n\
         fi",
    );
}

/// `holding_add` puts a `git` first on `PATH` whose `git worktree add` runs Git's add, leaves a shell in
/// its process group that holds the add's standard error alone until `.release` appears or a minute
/// passes, publishes that shell's id as `.held` and its own as `.add`, and exits `code`.
#[cfg(target_os = "linux")]
fn holding_add(fx: &Fixture, code: i32) {
    let git = which("git");
    executable(
        &fx.bin.join("git"),
        &format!(
            "#!/bin/sh\n\
             if [ \"$1 $2\" = 'worktree add' ]; then\n\
             \x20 \"{git}\" \"$@\" || exit\n\
             \x20 ( n=0; while [ ! -e \"$STUB_LOG.release\" ] && [ \"$n\" -lt 6000 ]; do sleep 0.01; n=$((n + 1)); done ) > /dev/null < /dev/null &\n\
             \x20 printf '%s\\n' \"$!\" > \"$STUB_LOG.held.tmp\" && mv \"$STUB_LOG.held.tmp\" \"$STUB_LOG.held\"\n\
             \x20 printf '%s\\n' \"$$\" > \"$STUB_LOG.add.tmp\" && mv \"$STUB_LOG.add.tmp\" \"$STUB_LOG.add\"\n\
             \x20 exit {code}\n\
             fi\n\
             exec \"{git}\" \"$@\"\n",
            git = git.display()
        ),
    );
}

/// A `git worktree add` that exits 0 while a process of its group holds its standard error starts no
/// check until that stream ends: the add's leader stays unreaped, and once the holder ends the checks run.
#[cfg(target_os = "linux")]
#[test]
fn a_successful_add_starts_no_check_while_its_group_holds_standard_error() {
    let fx = Fixture::checking();
    let head = fx.commit(&[("chaos/notes.md", "n\n")]);
    holding_add(&fx, 0);
    let tool = fx.start(&Fixture::input(&[(&head, &fx.base)]));
    let add = process_id(&fx.logged(".add"));
    let held = process_id(&fx.logged(".held"));
    let exited = waited(|| zombie(add));
    std::thread::sleep(std::time::Duration::from_millis(300));
    let early = fx.ran();
    fs::write(fx.logged(".release"), "").expect("the holder is released");
    let run = finished(tool);
    let ended = waited(|| !alive(held) || zombie(held));
    assert!(exited, "the add's leader exits and stays unreaped");
    assert!(
        early.is_empty(),
        "a check started while the stream was held: {early:?}"
    );
    assert!(ended, "the holder ends");
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert!(!fx.ran().is_empty(), "the checks run once the stream ends");
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

/// A SIGTERM after a failed `git worktree add` exited, while a process of its group holds its standard
/// error, ends that group and exits 143 within [`LIMIT`], with no check run and no worktree left.
#[cfg(target_os = "linux")]
#[test]
fn a_signal_after_a_failed_add_exits_while_its_group_holds_standard_error_ends_the_group() {
    let fx = Fixture::checking();
    let head = fx.commit(&[("chaos/notes.md", "n\n")]);
    holding_add(&fx, 1);
    let tool = fx.start(&Fixture::input(&[(&head, &fx.base)]));
    let add = process_id(&fx.logged(".add"));
    let held = process_id(&fx.logged(".held"));
    let exited = waited(|| zombie(add));
    let sent = Instant::now();
    signal(tool.id(), libc::SIGTERM);
    let run = finished(tool);
    let elapsed = sent.elapsed();
    let ended = waited(|| !alive(held) || zombie(held));
    fs::write(fx.logged(".release"), "").expect("the holder is released");
    assert!(exited, "the add's leader exits and stays unreaped");
    assert!(
        elapsed < LIMIT,
        "the tool exits {elapsed:?} after the signal"
    );
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    assert_eq!(run.stderr, scanned(&head, &fx.base) + &swept(&[&head]));
    assert!(ended, "the holder in the add's group ends");
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

/// `logging_git` puts a `git` first on `PATH` that logs its first argument, and its second where it has
/// one, to the `.git` log, runs the shell text `after`, and then runs Git's own program.
fn logging_git(fx: &Fixture, after: &str) {
    fx.wrap_git_around(&format!(
        "printf '%s\\n' \"$1${{2:+ $2}}\" >> \"$STUB_LOG.git\"\n{after}"
    ));
}

/// `invoked` lists the Git commands the `.git` log holds, in the order they ran.
fn invoked(fx: &Fixture) -> Vec<String> {
    fs::read_to_string(fx.logged(".git"))
        .expect("the wrapper logs each Git command")
        .lines()
        .map(str::to_owned)
        .collect()
}

/// `hanging` is a fixture whose base holds the contract check's script with the marker line `first`
/// and the judges' library root, and a commit above that base whose changed files select both
/// checks, the contract check first. A `second` of `# hang` holds the judges' stand-in `cargo` until
/// the case ends it.
fn hanging(first: &str, second: &str) -> (Fixture, String) {
    let mut fx = Fixture::new();
    let (held, head) = fx.checks(first);
    fx.base = held;
    match second {
        "" => {}
        "# hang" => fx.set("STUB_HOLD", "1"),
        other => panic!("the judges' stand-in takes no marker {other:?}"),
    }
    (fx, head)
}

/// `zombie` holds when `/proc` reads `pid` as a process that ended and waits for its reap.
fn zombie(pid: libc::pid_t) -> bool {
    state(pid) == Some('Z')
}

/// `state` is the letter after the command in `/proc/<pid>/stat`, or `None` if reading the file fails,
/// the final `)` is missing, or only white space follows it.
fn state(pid: libc::pid_t) -> Option<char> {
    fs::read_to_string(Path::new("/proc").join(pid.to_string()).join("stat"))
        .ok()
        .and_then(|stat| {
            stat.rsplit_once(')')
                .and_then(|(_, rest)| rest.trim_start().chars().next())
        })
}

fn killpg(group: libc::pid_t, signal: i32) {
    // SAFETY: `killpg` takes two integers and touches no memory of the caller.
    assert_eq!(
        unsafe { libc::killpg(group, signal) },
        0,
        "the signal is sent"
    );
}

/// A SIGTERM to the tool once `git worktree add` returns, the worktree locked, exits 143, runs no check
/// and leaves no worktree registered or standing.
#[test]
fn a_signal_during_worktree_creation_leaves_no_worktree() {
    let fx = Fixture::checking();
    let head = fx.commit(&[("chaos/notes.md", "n\n")]);
    fx.wrap_git();
    let run = fx.push_signalled(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    assert_eq!(run.stderr, scanned(&head, &fx.base) + &swept(&[&head]));
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

/// Each of SIGINT, SIGTERM, SIGHUP and SIGQUIT to the tool while a check and its child run ends the check's
/// group,
/// runs no later check, prints no failure, removes the worktree and exits `128 + n`.
#[test]
fn each_signal_while_a_check_and_its_child_run_ends_the_group_and_removes_the_worktree() {
    for sent in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP, libc::SIGQUIT] {
        let (fx, head) = hanging("# hang", "");
        let tool = fx.start(&Fixture::input(&[(&head, &fx.base)]));
        let child = process_id(&fx.logged(".child"));
        let leader = process_id(&fx.logged(".leader"));
        signal(tool.id(), sent);
        let run = finished(tool);
        assert_eq!(run.code, Some(128 + sent), "{sent}: {}", run.stderr);
        let announced = announced(&head, &first());
        assert!(
            last_announced(&run.stderr, &announced),
            "{sent}: {}",
            run.stderr
        );
        assert!(group_ended(leader), "{sent}: the check's group ends");
        assert!(
            !alive(child) || zombie(child),
            "{sent}: the check's child ends"
        );
        assert_eq!(fx.ran(), [CONTRACT_CHECK], "{sent}");
        assert_eq!(fx.worktrees(), 1, "{sent}");
        assert!(fx.left().is_empty(), "{sent}: {:?}", fx.left());
    }
}

/// A SIGINT that arrives while the worktree is being removed after a SIGTERM changes nothing: the exit is
/// 143, the worktree is removed once and unregistered, and the check's leader had ended before the removal
/// started.
#[test]
fn two_signals_in_a_row_remove_the_worktree_once() {
    let (fx, head) = hanging("# hang", "");
    hold_removal(&fx);
    let tool = fx.start(&Fixture::input(&[(&head, &fx.base)]));
    let leader = process_id(&fx.logged(".leader"));
    signal(tool.id(), libc::SIGTERM);
    assert!(waited(|| fx.logged(".git").exists()), "the removal starts");
    signal(tool.id(), libc::SIGINT);
    fs::write(fx.logged(".release"), "").expect("the removal is released");
    let run = finished(tool);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    let announced = announced(&head, &first());
    assert!(last_announced(&run.stderr, &announced), "{}", run.stderr);
    assert_eq!(
        run.stderr.matches(announced.as_str()).count(),
        1,
        "{}",
        run.stderr
    );
    assert!(group_ended(leader), "the check's group ends");
    let removes = fs::read_to_string(fx.logged(".git")).expect("the wrapper logs the removal");
    assert_eq!(removes, "remove\n");
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

#[cfg(target_os = "linux")]
#[test]
fn a_completed_contract_check_stops_its_group_before_the_next_check() {
    let (fx, head) = hanging("# linger", "# hang");
    let tool = fx.start(&Fixture::input(&[(&head, &fx.base)]));
    let leader = process_id(&fx.logged(".leader"));
    let lingering = fx.lines(".lingering");
    signal(tool.id(), libc::SIGTERM);
    let run = finished(tool);
    assert_eq!(lingering.len(), 2);
    let ended = lingering.iter().all(|line| {
        let pid = line.parse().expect("the stand-in records its child PID");
        !alive(pid) || zombie(pid)
    });
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    let announced = announced(&head, &second());
    assert!(last_announced(&run.stderr, &announced), "{}", run.stderr);
    assert_eq!(
        run.stderr.matches(announced.as_str()).count(),
        1,
        "{}",
        run.stderr
    );
    assert!(group_ended(leader), "the running check's group ends");
    assert!(ended, "the completed contract arm stopped its child");
    assert_eq!(fx.ran(), [CONTRACT_CHECK, CONTRACT_CHECK, JUDGES_RUN]);
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

/// A SIGHUP that the tool's starter ignores, as `nohup` does, is still recorded: the check's group ends and
/// the exit is 129.
#[test]
fn an_ignored_signal_is_still_recorded() {
    let (fx, head) = hanging("# hang", "");
    let mut command = fx.tool();
    // SAFETY: the closure runs in the child before `execve` and calls `signal`, which is
    // async-signal-safe; its error path reads `errno`.
    unsafe {
        command.pre_exec(|| {
            if libc::signal(libc::SIGHUP, libc::SIG_IGN) == libc::SIG_ERR {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let tool = spawn_with_input(&mut command, Fixture::input(&[(&head, &fx.base)]));
    let leader = process_id(&fx.logged(".leader"));
    signal(tool.id(), libc::SIGHUP);
    let run = finished(tool);
    assert_eq!(run.code, Some(128 + libc::SIGHUP), "{}", run.stderr);
    let announced = announced(&head, &first());
    assert!(last_announced(&run.stderr, &announced), "{}", run.stderr);
    assert_eq!(
        run.stderr.matches(announced.as_str()).count(),
        1,
        "{}",
        run.stderr
    );
    assert!(group_ended(leader), "the check's group ends");
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

/// A SIGTERM that arrives while a ref line is planned ends the push with 143 once that Git read returns,
/// before any scan, guard or check.
#[test]
fn a_signal_while_a_ref_line_is_planned_ends_the_push() {
    let fx = Fixture::checking();
    let head = fx.commit(&[("chaos/notes.md", "n\n")]);
    fx.wrap_git_around(&format!(
        "if [ \"$1\" = rev-list ]; then {}; fi",
        signal_tool()
    ));
    let run = fx.push_signalled(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

/// SIGTERM takes precedence over the `git rev-list` failure: the tool exits 143 with empty standard error
/// before running any checks.
#[test]
fn a_signal_during_a_git_read_that_fails_exits_with_the_signal() {
    let fx = Fixture::checking();
    let head = fx.commit(&[("chaos/notes.md", "n\n")]);
    fx.wrap_git_around(&format!(
        "if [ \"$1\" = rev-list ]; then {}; exit 1; fi",
        signal_tool()
    ));
    let run = fx.push_signalled(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

/// When the tool receives SIGTERM after `git worktree add` registers the worktree, the tool exits 143
/// within [`LIMIT`]. The add's process group terminates, a `sleep` the add left in its group included, the
/// tool skips all checks and prints nothing after the scan, and only the original worktree remains
/// registered.
#[test]
fn a_signal_while_worktree_add_runs_stops_the_add() {
    let fx = Fixture::checking();
    let head = fx.commit(&[("chaos/notes.md", "n\n")]);
    let git = which("git");
    executable(
        &fx.bin.join("git"),
        &format!(
            "#!/bin/sh\n\
             if [ \"$1 $2\" = 'worktree add' ]; then\n\
             \x20 \"{git}\" \"$@\" || exit\n\
             \x20 sleep 600 > /dev/null 2>&1 < /dev/null &\n\
             \x20 printf '%s\\n' \"$!\" > \"$STUB_LOG.held.tmp\" && mv \"$STUB_LOG.held.tmp\" \"$STUB_LOG.held\"\n\
             \x20 printf '%s\\n' \"$$\" > \"$STUB_LOG.add.tmp\" && mv \"$STUB_LOG.add.tmp\" \"$STUB_LOG.add\"\n\
             \x20 n=0\n\
             \x20 while [ ! -e \"$STUB_LOG.release\" ] && [ \"$n\" -lt 6000 ]; do sleep 0.01; n=$((n + 1)); done\n\
             \x20 exit 0\n\
             fi\n\
             exec \"{git}\" \"$@\"\n",
            git = git.display()
        ),
    );
    let tool = fx.start(&Fixture::input(&[(&head, &fx.base)]));
    let add = process_id(&fx.logged(".add"));
    let held = process_id(&fx.logged(".held"));
    // SAFETY: `getpgid` takes one integer and touches no memory of the caller.
    let grouped = unsafe { libc::getpgid(held) } == add;
    let live = alive(held) && !zombie(held);
    let sent = Instant::now();
    signal(tool.id(), libc::SIGTERM);
    let run = finished(tool);
    let elapsed = sent.elapsed();
    let ended = waited(|| !alive(held) || zombie(held));
    if !ended {
        // SAFETY: `kill` takes two integers and touches no memory of the caller.
        unsafe { libc::kill(held, libc::SIGKILL) };
    }
    assert!(grouped, "the add's sleep stands in the add's group");
    assert!(live, "the add's sleep runs when the signal is sent");
    assert!(
        elapsed < LIMIT,
        "the tool exits {elapsed:?} after the signal"
    );
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    assert_eq!(run.stderr, scanned(&head, &fx.base) + &swept(&[&head]));
    assert!(ended, "the add's sleep ends");
    assert!(group_ended(add), "the add's group ends");
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

/// The case reads the stopped tool's state from `/proc`, so it runs on Linux alone.
#[cfg(target_os = "linux")]
#[test]
fn a_signal_recorded_before_the_leader_s_reap_ends_what_the_leader_left() {
    let (fx, head) = hanging("# release", "");
    let tool = fx.start(&Fixture::input(&[(&head, &fx.base)]));
    let child = process_id(&fx.logged(".child"));
    let leader = process_id(&fx.logged(".leader"));
    let pid = libc::pid_t::try_from(tool.id()).expect("a process id fits pid_t");
    signal(tool.id(), libc::SIGSTOP);
    assert!(waited(|| state(pid) == Some('T')), "the tool stops");
    signal(tool.id(), libc::SIGTERM);
    fs::write(fx.logged(".release"), "").expect("the leader is released");
    assert!(waited(|| zombie(leader)), "the leader exits unreaped");
    signal(tool.id(), libc::SIGCONT);
    let run = finished(tool);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    let announced = announced(&head, &first());
    assert!(last_announced(&run.stderr, &announced), "{}", run.stderr);
    assert_eq!(
        run.stderr.matches(announced.as_str()).count(),
        1,
        "{}",
        run.stderr
    );
    assert!(group_ended(leader), "the leader's group ends");
    assert!(!alive(child) || zombie(child), "the leader's child ends");
    assert_eq!(fx.ran(), [CONTRACT_CHECK]);
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

/// A line that the tool writes on a full pipe waits in a `poll` on a second open of the pipe that does
/// not block, and a signal ends that wait with nobody reading. The tool's standard error is a pipe that
/// the case filled, on a descriptor that blocks, and the ref line it reads is malformed, so the refusal
/// is its first line. In the first arm the case looks at the tool's wait. In the second the kernel
/// refuses each `poll` of the tool, behind which the tool writes at once, as it does behind a `poll`
/// that reported room which another writer took: a write on the descriptor the tool was given sleeps
/// there, whatever the tool polls. In each the signal goes once the tool has opened the pipe again, and in
/// the second once it pauses behind a write that the full pipe refused. In both a SIGTERM ends the tool
/// 143, the pipe holds the case's bytes
/// alone, and the given descriptor keeps its file status flags.
#[cfg(target_os = "linux")]
#[test]
fn a_signal_ends_the_wait_of_a_line_for_a_pipe_that_another_writer_keeps_full() {
    use std::io::{Read, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::OpenOptionsExt;
    for refused in [false, true] {
        let fx = Fixture::new();
        let (mut reader, writer) = io::pipe().expect("the pipe is made");
        let kept = writer.try_clone().expect("the write end is duplicated");
        let flags = status_flags(&kept);
        let filler = fs::File::options()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(format!("/proc/self/fd/{}", kept.as_raw_fd()))
            .expect("the pipe opens a second time");
        let fill = filled(&filler);
        drop(filler);
        let mut command = fx.tool_at(&fx.top);
        command
            .current_dir(&fx.repo)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(writer);
        if refused {
            // SAFETY: `polls_refused` makes three system calls, and it neither formats nor allocates. Where
            // the kernel refuses its filter, `spawn` returns that error.
            unsafe { command.pre_exec(crate::process_support::polls_refused) };
        }
        let mut child = command.spawn().expect("the tool starts");
        drop(command);
        let mut stdin = child.stdin.take().expect("standard input is piped");
        let tool = Tool::from(child);
        stdin
            .write_all(b"no ref line\n")
            .expect("the line is written");
        drop(stdin);
        assert!(
            waited(|| reopened(tool.id(), 2)),
            "{refused}: the tool opens its full pipe again"
        );
        if refused {
            assert!(
                waited(|| sleeps_and_wakes(tool.id())),
                "the tool pauses behind each write that the full pipe refuses"
            );
        } else {
            waits_on_a_second_open(tool.id(), 2);
        }
        signal(tool.id(), libc::SIGTERM);
        let run = finished(tool);
        assert_eq!(run.code, Some(128 + libc::SIGTERM), "{refused}");
        assert_eq!(status_flags(&kept), flags, "{refused}");
        drop(kept);
        let mut held = Vec::new();
        reader.read_to_end(&mut held).expect("the pipe is read");
        assert!(held == vec![0; fill], "{refused}: {} bytes", held.len());
    }
}

#[test]
fn a_signal_blocked_at_the_tool_s_start_is_still_recorded() {
    let (fx, head) = hanging("# hang", "");
    let mut command = fx.tool();
    // SAFETY: the closure runs in the child before `execve` and calls `sigemptyset`, `sigaddset` and
    // `sigprocmask`, which are async-signal-safe, on a set on its own stack.
    unsafe {
        command.pre_exec(|| {
            let mut set: libc::sigset_t = std::mem::zeroed();
            libc::sigemptyset(&mut set);
            libc::sigaddset(&mut set, libc::SIGTERM);
            if libc::sigprocmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) == 0 {
                Ok(())
            } else {
                Err(io::Error::last_os_error())
            }
        });
    }
    let tool = spawn_with_input(&mut command, Fixture::input(&[(&head, &fx.base)]));
    let leader = process_id(&fx.logged(".leader"));
    signal(tool.id(), libc::SIGTERM);
    let run = finished(tool);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    let announced = announced(&head, &first());
    assert!(last_announced(&run.stderr, &announced), "{}", run.stderr);
    assert_eq!(
        run.stderr.matches(announced.as_str()).count(),
        1,
        "{}",
        run.stderr
    );
    assert!(group_ended(leader), "the check's group ends");
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

#[test]
fn a_check_that_ignores_the_recorded_signals_still_ends() {
    let (fx, head) = hanging("# deaf", "");
    let tool = fx.start(&Fixture::input(&[(&head, &fx.base)]));
    let child = process_id(&fx.logged(".child"));
    let leader = process_id(&fx.logged(".leader"));
    signal(tool.id(), libc::SIGTERM);
    let run = finished(tool);
    let ended = group_ended(leader);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    let announced = announced(&head, &first());
    assert!(last_announced(&run.stderr, &announced), "{}", run.stderr);
    assert_eq!(
        run.stderr.matches(announced.as_str()).count(),
        1,
        "{}",
        run.stderr
    );
    assert!(ended, "the check's group ends");
    assert!(!alive(child) || zombie(child), "the check's child ends");
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

#[test]
fn a_signal_to_the_tool_s_group_during_the_removal_leaves_no_worktree_registered() {
    let (fx, head) = hanging("# hang", "");
    hold_removal(&fx);
    let mut command = fx.tool();
    command.process_group(0);
    let tool = spawn_with_input(&mut command, Fixture::input(&[(&head, &fx.base)]));
    let group = libc::pid_t::try_from(tool.id()).expect("a process id fits pid_t");
    let leader = process_id(&fx.logged(".leader"));
    signal(tool.id(), libc::SIGTERM);
    assert!(waited(|| fx.logged(".git").exists()), "the removal starts");
    killpg(group, libc::SIGINT);
    fs::write(fx.logged(".release"), "").expect("the removal is released");
    let run = finished(tool);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    let announced = announced(&head, &first());
    assert!(last_announced(&run.stderr, &announced), "{}", run.stderr);
    assert_eq!(
        run.stderr.matches(announced.as_str()).count(),
        1,
        "{}",
        run.stderr
    );
    assert!(group_ended(leader), "the check's group ends");
    let removes = fs::read_to_string(fx.logged(".git")).expect("the wrapper logs the removal");
    assert_eq!(removes, "remove\n");
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

/// A SIGTERM while the comparison base is read, the first Git read of a ref line, ends the push with 143
/// once that read returns: no later Git read starts and nothing is printed.
#[test]
fn a_signal_during_the_first_read_of_a_ref_line_starts_no_later_read() {
    let fx = Fixture::checking();
    let head = fx.commit(&[("chaos/notes.md", "n\n")]);
    logging_git(
        &fx,
        &format!(
            "case \"$1 $3\" in 'cat-file '*'^{{commit}}') {} ;; esac",
            signal_tool()
        ),
    );
    let run = fx.push_signalled(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    assert!(run.stderr.is_empty(), "{}", run.stderr);
    assert_eq!(invoked(&fx), ["remote", "cat-file -e"]);
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert_eq!(fx.worktrees(), 1);
}

/// A SIGTERM while the guard lists a tip's chaos tree, its first Git read, ends the push with 143 once that
/// read returns: the guard starts no later read, and nothing is printed after the scan.
#[test]
fn a_signal_during_the_first_read_of_the_guard_starts_no_later_read() {
    let fx = Fixture::new();
    let base = contract(&fx);
    let head = fx.commit(&[("chaos/receipts/run/row.json", r#"{"a": 1}"#)]);
    logging_git(
        &fx,
        &format!(
            "if [ \"$1 $2\" = 'ls-tree -r' ]; then {}; fi",
            signal_tool()
        ),
    );
    let run = fx.push_signalled(&[(&head, &base)]);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    assert_eq!(run.stderr, scanned(&head, &base) + &swept(&[&head]));
    let invoked = invoked(&fx);
    assert_eq!(
        invoked.last().map(String::as_str),
        Some("ls-tree -r"),
        "{invoked:?}"
    );
    assert_eq!(
        invoked.iter().filter(|name| *name == "ls-tree -r").count(),
        1
    );
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert_eq!(fx.worktrees(), 1);
}

/// A SIGTERM while the guard reads a pushed commit's records exits 143 and prints no failure; the guard's
/// read is the last Git command, so no worktree is added or removed after it.
#[test]
fn a_signal_during_the_guard_s_read_of_pushed_records_exits_with_the_signal() {
    let fx = Fixture::new();
    let base = contract(&fx);
    let recorded = fx.commit(&[(
        "chaos/receipts/run/row.json",
        r#"{"account": 123456789012}"#,
    )]);
    fx.git(&["rm", "-q", "--", "chaos/receipts/run/row.json"]);
    fx.git(&["commit", "-q", "-m", "remove the record"]);
    let clean = fx.git(&["rev-parse", "HEAD"]);
    logging_git(
        &fx,
        &format!("if [ \"$1\" = diff-tree ]; then {}; fi", signal_tool()),
    );
    let run = fx.push_signalled(&[(&clean, &base)]);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    assert_eq!(
        run.stderr,
        scanned(&clean, &base) + &swept(&[&clean, &recorded])
    );
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    let logged = invoked(&fx);
    assert_eq!(
        logged.last().map(String::as_str),
        Some("diff-tree -r"),
        "the guard's read is the last Git command: {logged:?}"
    );
    assert_eq!(fx.worktrees(), 1);
}

/// A SIGTERM that first arrives while the worktree is removed after every check passed exits 143; the
/// worktree is removed once and unregistered, and nothing is printed after the last check's announcement.
/// The judges' Cargo row, the last check, runs on Linux alone, so the case does too.
#[cfg(target_os = "linux")]
#[test]
fn a_signal_during_the_removal_after_passing_checks_exits_with_the_signal() {
    let (fx, head) = hanging("", "");
    fx.wrap_git_around(
        &format!(
            "if [ \"$1 $2\" = 'worktree remove' ]; then printf 'remove\\n' >> \"$STUB_LOG.git\"; {}; fi",
            signal_tool()
        ),
    );
    let run = fx.push_signalled(&[(&head, &fx.base)]);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    assert!(
        run.stderr.contains("findings: tip 0, base 0"),
        "{}",
        run.stderr
    );
    assert_eq!(fx.ran(), [CONTRACT_CHECK; 2]);
    assert_eq!(invoked(&fx), ["remove", "remove"]);
    assert_eq!(fx.worktrees(), 1);
    assert!(fx.left().is_empty(), "{:?}", fx.left());
}

/// A SIGTERM during the first of two scans ends the push with 143 once that scan returns: the second scan
/// is not announced.
#[test]
fn a_signal_during_the_first_of_two_scans_starts_no_second_scan() {
    let fx = Fixture::new();
    let first = fx.commit(&[("notes/a.txt", "a\n")]);
    let second = fx.commit(&[("notes/b.txt", "b\n")]);
    logging_git(
        &fx,
        &format!(
            "if [ \"$1 $2 $#\" = 'rev-list --count 3' ] && [ ! -e \"$STUB_LOG.sent\" ]; then : > \"$STUB_LOG.sent\"; {}; fi",
            signal_tool()
        ),
    );
    let run = fx.push_signalled(&[(&first, &fx.base), (&second, &fx.base)]);
    assert_eq!(run.code, Some(128 + libc::SIGTERM), "{}", run.stderr);
    assert_eq!(run.stderr, scanned(&first, &fx.base));
    let logged = invoked(&fx);
    let counts: Vec<usize> = logged
        .iter()
        .enumerate()
        .filter(|(_, command)| *command == "rev-list --count")
        .map(|(at, _)| at)
        .collect();
    // The plan counts the range of each of the two lines, and the first scan then counts its own.
    assert_eq!(
        counts.len(),
        3,
        "the first scan counts its commits and no second scan starts: {logged:?}"
    );
    assert!(
        logged.len() > counts[2] + 1,
        "the first scan reads on after its count: {logged:?}"
    );
    assert!(fx.ran().is_empty(), "{:?}", fx.ran());
    assert_eq!(fx.worktrees(), 1);
}

/// A SIGTERM during a Git read of a refused row's selecting paths ends the push with 143 once
/// that read returns. The signalled read is the final read of those paths.
#[cfg(target_os = "linux")]
#[test]
fn a_signal_during_a_read_of_the_selecting_paths_starts_no_further_read() {
    let mut fx = Fixture::new();
    fx.set("STUB_CARGO", "1");
    let first = fx.commit(&[(HOST_STOP_CASES, "")]);
    let second = fx.commit(&[("scripts/host-stop-fixtures/operator.json", "{}\n")]);
    let tip = fx.commit(&[("scripts/host-stop-fixtures/other.json", "{}\n")]);
    for (at, reads) in [
        ("ls-tree", vec!["ls-tree"]),
        ("diff", vec!["ls-tree", "diff"]),
    ] {
        fx.clear();
        let _ = fs::remove_file(fx.logged(".sent"));
        fx.wrap_git_around(&format!(
            "if [ -e \"$STUB_LOG.leaders\" ]; then \
             case \"$1\" in ls-tree|diff) printf '%s\\n' \"$1\" >> \"$STUB_LOG.git\";; esac; \
             if [ \"$1\" = {at} ] && [ ! -e \"$STUB_LOG.sent\" ]; then : > \"$STUB_LOG.sent\"; {}; fi; fi",
            signal_tool()
        ));
        let run = fx.push_signalled(&[(&tip, &first), (&tip, &second)]);
        assert_eq!(run.code, Some(128 + libc::SIGTERM), "{at}: {}", run.stderr);
        assert_eq!(invoked(&fx), reads, "{at}: {}", run.stderr);
        assert!(!run.stderr.contains("failed:"), "{at}: {}", run.stderr);
        assert_eq!(fx.ran(), [HOST_STOP_RUN], "{at}");
        assert_eq!(fx.worktrees(), 1, "{at}");
    }
}

#[test]
fn a_stand_in_waits_at_its_step_for_the_case_s_mark_and_signals_no_process() {
    use std::os::unix::process::ExitStatusExt;

    let fx = Fixture::new();
    let stand_in = fx.bin.join("stand-in");
    executable(&stand_in, &format!("#!/bin/sh\n{}\n", signal_tool()));
    let body = r#""$1"; : > "$STUB_LOG.returned"; read released || :"#;
    let start = || {
        fx.command("/bin/sh")
            .args(["-c", body, "sh"])
            .arg(&stand_in)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .map(Held)
            .expect("the parent starts")
    };
    let mut parent = start();
    assert!(
        waited(|| fx.logged(".waiting").exists()),
        "the stand-in finds no mark and waits"
    );
    assert!(fx.logged(".reached").exists());
    assert!(
        !fx.logged(".returned").exists(),
        "the stand-in waits for the case's mark"
    );
    fs::write(fx.logged(".signalled"), "").expect("the mark is written");
    assert!(
        waited(|| fx.logged(".returned").exists()),
        "the stand-in returns once the mark stands"
    );
    assert_eq!(
        parent.0.try_wait().expect("the parent is polled"),
        None,
        "the parent runs on behind the stand-in"
    );
    drop(parent.0.stdin.take());
    let status = parent.0.wait().expect("the parent is reaped");
    assert_eq!(status.code(), Some(0), "{status}");
    fx.clear();
    fs::remove_file(fx.logged(".returned")).expect("the mark is removed");
    let mut parent = start();
    let group = libc::pid_t::try_from(parent.0.id()).expect("a process id fits pid_t");
    assert!(
        waited(|| fx.logged(".waiting").exists()),
        "the stand-in finds no mark and waits"
    );
    signal(parent.0.id(), libc::SIGTERM);
    let status = parent.0.wait().expect("the parent is reaped");
    fs::write(fx.logged(".signalled"), "").expect("the stand-in is let go");
    let ended = group_ended(group);
    assert_eq!(status.signal(), Some(libc::SIGTERM), "{status}");
    assert!(
        ended,
        "the stand-in sees the mark and ends before the fixture is removed"
    );
    assert!(!fx.logged(".returned").exists());
    assert!(!fx.logged(".unsent").exists());
}

struct Held(std::process::Child);

impl Drop for Held {
    fn drop(&mut self) {
        if let Ok(group) = libc::pid_t::try_from(self.0.id())
            && self.0.try_wait().is_ok_and(|status| status.is_none())
        {
            killpg(group, libc::SIGKILL);
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
