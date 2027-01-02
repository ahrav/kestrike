//! The read-only word `running-file`, which names the file that the unit's main process executes at the word's
//! read and each executable the deployment can start.
//!
//! The command lines the word refuses go through the built program. Every other case calls
//! `running_file::lines` in its own process over two replies that the case scripts, so no case asks a service
//! manager: a third ask fails the case, and so does a run that asked once. One case re-executes this test
//! binary as its child ([`child`]), which calls `running_file::word` and exits with its status, so the word's
//! write to a standard output that refuses it reaches a real process.
//!
//! An expected text is written out whole in its case. A digest in it is the one `sha256sum` prints for the
//! file, and a path in it is spelled by [`spelled`], which states the rule of the word's lines and calls no
//! function of the program. The running process is this test binary, a copy of the built program or the built
//! program itself. A file that a case starts is one `/bin/cp` made, or a program of the host: a child that
//! another case forks holds a copy of each descriptor this process has open for writing until its exec, and
//! the kernel starts no file that is open for writing.

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;

use kestrike_reconciler::running_file;

use super::*;

/// The line with which `parse` refuses a command line of the word.
const REFUSED: &str = "expected `--kept <file>` any number of times after running-file, each path absolute and \
                       none given twice";

/// The invocation that the scripted replies name.
const INVOCATION: &str = "0123456789abcdef0123456789abcdef";

/// The reply for a unit that the manager does not hold: no process, no invocation and no `ExecStart=` line.
const UNHELD: &str = "MainPID=0\nActiveState=inactive\nInvocationID=\n";

/// What the word prints for a unit whose reply names no one path.
const PATHLESS: &str = "can-start from=unit executable-sha256=unread cause=the service manager's reply names \
                        no single path\n";

/// One reply of `systemctl show` for the unit's four properties, as a manager of systemd 252 prints them for
/// a unit that it holds: in an order of its own, with the unit's command as one `ExecStart={ ... }` line that
/// holds the time of its start.
fn reply(state: &str, pid: u32, invocation: &str, unit: &Path) -> String {
    let unit = unit.display();
    format!(
        "MainPID={pid}\nExecStart={{ path={unit} ; argv[]={unit} run --config \
         /etc/kestrike-reconciler/config.json ; ignore_errors=no ; start_time=[Wed 2026-12-30 04:00:00 UTC] ; \
         stop_time=[n/a] ; pid={pid} ; code=(null) ; status=0/0 }}\nActiveState={state}\n\
         InvocationID={invocation}\n"
    )
}

/// `reply` as the manager's first reply and as its second.
fn twice(reply: String) -> [Result<String, String>; 2] {
    [Ok(reply.clone()), Ok(reply)]
}

/// The text and the status of `running_file::lines` over `kept` and the two `replies`, handed out in order.
fn lines(kept: &[PathBuf], replies: [Result<String, String>; 2]) -> (String, u8) {
    let mut replies = replies.into_iter();
    let ask = || {
        let reply = replies.next();
        reply.expect("the word asked the service manager a third time")
    };
    let ended = running_file::lines(kept, ask);
    assert!(
        replies.next().is_none(),
        "the word asked the service manager once"
    );
    ended
}

/// A file of `text` at `name` in the scratch directory, with its SHA-256 as `sha256sum` prints it.
fn written(scratch: &Scratch, name: &str, text: &str) -> (PathBuf, String) {
    let path = scratch.write(name, text);
    let digest = sha256sum(&path);
    (path, digest)
}

/// A copy of the file `from` at `to`, which `/bin/cp` makes, with its SHA-256 as `sha256sum` prints it.
fn copied(from: &Path, to: &Path) -> String {
    let copy = Command::new("/bin/cp").arg(from).arg(to).status();
    assert!(copy.unwrap().success(), "the copy of {}", from.display());
    sha256sum(to)
}

/// The built program started from `file` with `--help` over a full stream, where it stays alive in its write
/// until [`released`] takes it with the stream.
fn alive(file: &Path) -> (Child, std::os::unix::net::UnixStream) {
    let mut command = Command::new(file);
    command.arg("--help").stderr(Stdio::piped());
    let stream = at_a_full_stream(&mut command);
    (command.spawn().unwrap(), stream)
}

/// The `running` line of a process `pid` whose replies hold and whose file has the digest `digest`.
fn running(pid: u32, digest: &str) -> String {
    format!("running invocation={INVOCATION} pid={pid} executable-sha256={digest}\n")
}

/// A path as the word's lines spell it, byte by byte, by the rule of `escape_ascii`: a backslash stands ahead of
/// a backslash, a single quote and a double quote; a tab, a carriage return and a line feed read `\t`, `\r` and
/// `\n`; every other byte from a blank to `~` stands as itself; and any other byte reads `\x` and its two
/// lowercase hexadecimal digits.
fn spelled(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt as _;
    let mut spelled = String::new();
    for &byte in path.as_os_str().as_bytes() {
        match byte {
            b'\\' | b'\'' | b'"' => spelled.extend(['\\', char::from(byte)]),
            b'\t' => spelled.push_str("\\t"),
            b'\r' => spelled.push_str("\\r"),
            b'\n' => spelled.push_str("\\n"),
            b' '..=b'~' => spelled.push(char::from(byte)),
            _ => spelled.push_str(&format!("\\x{byte:02x}")),
        }
    }
    spelled
}

/// The line of a file whose digest was read: `from` is `unit` or `kept`.
fn can_start(from: &str, digest: &str, path: &Path) -> String {
    let path = spelled(path);
    format!("can-start from={from} executable-sha256={digest} path={path}\n")
}

/// The line of a file whose digest was not read, with the `cause`.
fn unread(from: &str, cause: &str, path: &Path) -> String {
    let path = spelled(path);
    format!("can-start from={from} executable-sha256=unread cause={cause} path={path}\n")
}

/// The SHA-256 of this test binary, the file that this process executes, as `sha256sum` prints it.
fn own_digest() -> String {
    sha256sum(&std::env::current_exe().unwrap())
}

/// Each command line of the word that the program refuses ends 2 with nothing on standard output and, on
/// standard error, the word's refusal and the usage: a relative path, a path given twice, also where the two
/// spellings differ and are equal as paths, a `--kept` with no path behind it, and any other argument. The
/// paths name no file, and the refusal is the whole of standard error, so no line of a read stands beside it.
#[test]
fn a_refused_command_line_ends_2_with_the_usage_and_nothing_on_standard_output() {
    let refusal = format!("kestrike-reconciler: {REFUSED}\n{}", init::USAGE);
    let lines: [&[&str]; 8] = [
        &["--kept", "relative/kept"],
        &["--kept", "/nonexistent/kept", "--kept", "/nonexistent/kept"],
        &[
            "--kept",
            "/nonexistent/kept",
            "--kept",
            "/nonexistent//kept/",
        ],
        &["--kept"],
        &["--kept", "/nonexistent/kept", "--kept"],
        &["/nonexistent/kept"],
        &["--config", "/nonexistent/config.json"],
        &["--kept", "/nonexistent/kept", "--unit", "/nonexistent/unit"],
    ];
    for words in lines {
        let args: Vec<&OsStr> = (["running-file"].iter().chain(words))
            .map(OsStr::new)
            .collect();
        let output = binary(&args);
        let printed = String::from_utf8_lossy(&output.stdout).into_owned();
        assert_eq!(
            (output.status.code(), printed, stderr(&output)),
            (Some(2), String::new(), refusal.clone()),
            "{words:?}"
        );
    }
}

/// RUNNING-BOUND: the `running` line states the file that the unit's main process executes at the read, and the
/// unit's line the file that stands at the unit's path. A copy of the built program runs, and another file is
/// renamed over its name: the first line holds the copy's digest and the second the other file's. A word that
/// hashed the unit's path for the running file would print the other file's digest twice, and one that hashed
/// its own image the digest of this test binary.
#[test]
fn the_running_line_states_the_file_the_process_executes_and_the_unit_s_line_the_file_at_its_path()
{
    let scratch = Scratch::new("running-file-replaced");
    let unit = scratch.path().join("unit");
    let started = copied(env!("CARGO_BIN_EXE_kestrike-reconciler").as_ref(), &unit);
    let (child, stream) = alive(&unit);
    let pid = child.id();
    let (other, installed) = written(&scratch, "other", "another file at the unit's path\n");
    fs::rename(&other, &unit).unwrap();
    let ended = lines(&[], twice(reply("active", pid, INVOCATION, &unit)));
    let (output, _) = released(child, stream);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_ne!(started, installed);
    let expected = running(pid, &started) + &can_start("unit", &installed, &unit);
    assert_eq!(ended, (expected, 0));
}

/// RUNNING-BOUND: two replies that differ bind no running file. The second reply differs from the first in
/// its `InvocationID` line alone, in another run in its `MainPID` line alone, and in a third in its
/// `ActiveState` line alone: the `running` line reads `unread` with the cause and states neither the invocation
/// nor the process ID, the unit's file is still read, and the status is 1. Both replies name a process that
/// lives and that this user reads, and the first reads an active unit, so a word that asked once, or compared
/// one of the three fields or the invocation and the process ID alone, would print a digest.
#[test]
fn replies_that_differ_in_the_invocation_alone_or_in_the_process_id_alone_bind_no_running_file() {
    let scratch = Scratch::new("running-file-differs");
    let (unit, installed) = written(&scratch, "unit", "the file at the unit's path\n");
    let (pid, parent) = (std::process::id(), std::os::unix::process::parent_id());
    let first = reply("active", pid, INVOCATION, &unit);
    let restarted = first.replace(INVOCATION, "fedcba9876543210fedcba9876543210");
    let other = first.replace(&format!("MainPID={pid}\n"), &format!("MainPID={parent}\n"));
    let stopping = first.replace("ActiveState=active\n", "ActiveState=deactivating\n");
    let expected =
        "running executable-sha256=unread cause=the service manager's two replies differ\n"
            .to_owned()
            + &can_start("unit", &installed, &unit);
    let seconds = [
        (restarted, "InvocationID"),
        (other, "MainPID"),
        (stopping, "ActiveState"),
    ];
    for (second, differs) in seconds {
        assert_ne!(second, first, "{differs}");
        let ended = lines(&[], [Ok(first.clone()), Ok(second)]);
        assert_eq!(ended, (expected.clone(), 1), "{differs}");
    }
}

/// RUNNING-BOUND: the word reads the running file between its two asks. A copy of the built program runs as
/// the unit's process. The first ask returns the reply that names it, and the second ask lets that process end
/// and takes its status before it returns the equal reply: the `running` line holds the copy's digest, so the
/// read stood ahead of the second ask. A word that asked twice ahead of its read would find no file behind the
/// link of a process that is gone and print `unread`. The case counts its asks, which are two.
#[test]
fn a_process_that_ends_at_the_second_ask_keeps_its_digest_on_the_running_line() {
    let scratch = Scratch::new("running-file-between");
    let unit = scratch.path().join("unit");
    let started = copied(env!("CARGO_BIN_EXE_kestrike-reconciler").as_ref(), &unit);
    let (child, stream) = alive(&unit);
    let pid = child.id();
    let answer = reply("active", pid, INVOCATION, &unit);
    let mut living = Some((child, stream));
    let mut asks = 0;
    let ask = || {
        asks += 1;
        if asks == 2 {
            let (child, stream) = living.take().unwrap();
            let (output, _) = released(child, stream);
            assert_eq!(output.status.code(), Some(0), "{output:?}");
        }
        Ok(answer.clone())
    };
    let ended = running_file::lines(&[], ask);
    assert_eq!(asks, 2, "the asks of the service manager");
    let expected = running(pid, &started) + &can_start("unit", &started, &unit);
    assert_eq!(ended, (expected, 0));
}

/// RUNNING-BOUND: for a unit that is not active the word establishes no running digest, also where the reply
/// names a process that lives, and the cause names the unit's state. The reply of a unit that the manager does
/// not hold reads `inactive` with `MainPID=0`, and two further pairs of replies read `deactivating` and
/// `activating` with the process ID of a child that runs the built program: each `running` line reads `unread`
/// with the reply's `ActiveState` line as its cause, and every file the word can name is still read. A unit of
/// `Type=exec`, as the shipped unit is, reads `activating` until its main process's `execve` of the program
/// has succeeded (`systemd.service(5)`). A word for which any process that lives counted would print the
/// child's digest for both states, and one that took `activating` for a unit that runs would print it for that
/// state and end 0.
#[test]
fn a_unit_that_is_not_active_binds_no_running_file_also_where_its_process_lives() {
    let scratch = Scratch::new("running-file-inactive");
    let (unit, installed) = written(&scratch, "unit", "the file at the unit's path\n");
    let (kept, held) = written(&scratch, "kept", "a kept file\n");
    let unheld = lines(std::slice::from_ref(&kept), twice(UNHELD.to_owned()));
    let expected = "running executable-sha256=unread cause=ActiveState=inactive\n".to_owned()
        + PATHLESS
        + &can_start("kept", &held, &kept);
    assert_eq!(unheld, (expected, 1));
    let (child, stream) = alive(env!("CARGO_BIN_EXE_kestrike-reconciler").as_ref());
    let [stopping, starting] = ["deactivating", "activating"].map(|state| {
        let replies = twice(reply(state, child.id(), INVOCATION, &unit));
        lines(std::slice::from_ref(&kept), replies)
    });
    let (output, _) = released(child, stream);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    let listed = can_start("unit", &installed, &unit) + &can_start("kept", &held, &kept);
    let expected =
        "running executable-sha256=unread cause=ActiveState=deactivating\n".to_owned() + &listed;
    assert_eq!(stopping, (expected, 1));
    let expected =
        "running executable-sha256=unread cause=ActiveState=activating\n".to_owned() + &listed;
    assert_eq!(starting, (expected, 1));
}

/// RUNNING-BOUND: two equal replies that read an active unit bind no running file where they state no process
/// ID above 0, or no invocation of 32 lowercase hexadecimal digits, and the cause is that line of the reply.
/// With `MainPID=0` the `running` line reads `cause=MainPID=0`. With the process ID of this test, whose file
/// this user reads, and an invocation that is empty, one of 31 digits, one of 32 digits whose last is an
/// upper-case letter, one of 33 digits and one of 32 characters whose last is the letter `g`, it reads
/// `cause=InvocationID=` and that value. Each run still reads the unit's file and ends 1. A word that took the
/// process ID as the reply states it would read the link of process 0 and print the system's error beside the
/// invocation, and one that took any invocation would print this test binary's digest and end 0. So would a
/// word that admitted an invocation of 33 digits, for the fourth value, and one that took every lowercase
/// letter as a digit, for the fifth.
#[test]
fn an_active_unit_with_no_process_id_or_no_invocation_of_32_digits_binds_no_running_file() {
    let scratch = Scratch::new("running-file-unbound");
    let (unit, installed) = written(&scratch, "unit", "the file at the unit's path\n");
    let unit_line = can_start("unit", &installed, &unit);
    let ended = lines(&[], twice(reply("active", 0, INVOCATION, &unit)));
    let expected = format!("running executable-sha256=unread cause=MainPID=0\n{unit_line}");
    assert_eq!(ended, (expected, 1));
    let invocations = [
        "",
        "0123456789abcdef0123456789abcde",
        "0123456789abcdef0123456789abcdeF",
        "0123456789abcdef0123456789abcdef0",
        "0123456789abcdef0123456789abcdeg",
    ];
    assert_eq!(invocations.map(str::len), [0, 31, 32, 33, 32], "premise");
    for invocation in invocations {
        let replies = twice(reply("active", std::process::id(), invocation, &unit));
        let ended = lines(&[], replies);
        let expected = format!(
            "running executable-sha256=unread cause=InvocationID={invocation}\n{unit_line}"
        );
        assert_eq!(ended, (expected, 1), "{invocation:?}");
    }
}

/// A read of the running file that the system refuses reads `unread` with the system's error, and behind it
/// the word still reads every file it can name and ends 1. The replies name a child that ended and that the
/// case has not reaped, whose `/proc/<pid>/exe` names no file: the `running` line keeps the invocation and the
/// process ID, since the two replies hold, and the unit's file and the kept file are read. A word that stopped
/// at its first failure would print one line, and one that ended 0 would report every digest as read.
#[test]
fn a_process_that_ended_unreaped_reads_unread_and_every_file_is_still_read_at_status_1() {
    let scratch = Scratch::new("running-file-ended");
    let (unit, installed) = written(&scratch, "unit", "the file at the unit's path\n");
    let (kept, held) = written(&scratch, "kept", "a kept file\n");
    let mut child = Command::new("/bin/true").spawn().unwrap();
    let pid = child.id();
    let mut ended = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
    // The wait is made once, with no retry of an interrupted call: no code of this target installs a signal
    // handler in this process, since `signal::install` runs in the children that call `run::serve` alone.
    //
    // SAFETY: `ended` is writable for one `siginfo_t`, and `pid` names a child of this process that no call
    // has waited for. `WNOWAIT` leaves the ended child unreaped.
    let waited = unsafe {
        libc::waitid(
            libc::P_PID,
            pid,
            ended.as_mut_ptr(),
            libc::WEXITED | libc::WNOWAIT,
        )
    };
    assert_eq!(waited, 0, "{}", std::io::Error::last_os_error());
    let printed = lines(
        std::slice::from_ref(&kept),
        twice(reply("active", pid, INVOCATION, &unit)),
    );
    assert!(child.wait().unwrap().success());
    let expected = running(pid, "unread cause=No such file or directory (os error 2)")
        + &can_start("unit", &installed, &unit)
        + &can_start("kept", &held, &kept);
    assert_eq!(printed, (expected, 1));
}

/// A manager that gives no reply, and a reply that names no one path, leave the lines that need them `unread`
/// with the cause, and the kept file is still read. With no reply the `running` line and the unit's line both
/// read the manager's cause. A reply with no `ExecStart=` line, and one with two, bind the running file, this
/// test binary, and give the unit no path. A word that returned at the manager's failure would print no line
/// of the kept file.
#[test]
fn a_manager_that_fails_or_names_no_one_path_leaves_its_lines_unread_and_the_kept_file_read() {
    let scratch = Scratch::new("running-file-manager");
    let (kept, held) = written(&scratch, "kept", "a kept file\n");
    let kept_line = can_start("kept", &held, &kept);
    let cause = "/usr/bin/systemctl ended with exit status: 1";
    let failed = [Err(cause.to_owned()), Err(cause.to_owned())];
    let expected = format!(
        "running executable-sha256=unread cause={cause}\n\
         can-start from=unit executable-sha256=unread cause={cause}\n{kept_line}"
    );
    assert_eq!(lines(std::slice::from_ref(&kept), failed), (expected, 1));
    let pid = std::process::id();
    let none = format!("MainPID={pid}\nActiveState=active\nInvocationID={INVOCATION}\n");
    let command =
        |path: &str| format!("ExecStart={{ path={path} ; argv[]={path} ; status=0/0 }}\n");
    let two = command("/bin/true") + &command("/bin/false") + &none;
    let expected = running(pid, &own_digest()) + PATHLESS + &kept_line;
    for (reply, paths) in [(none, "no path"), (two, "two paths")] {
        let ended = lines(std::slice::from_ref(&kept), twice(reply));
        assert_eq!(ended, (expected.clone(), 1), "{paths}");
    }
}

/// STARTS-NOTHING-IT-NAMES: a named path that is absent, a symbolic link or no regular file reads `unread`
/// with its cause and its path, and the lines of the other files stand. The kept files are a path with no
/// entry, a link to a file that reads, a directory, that file itself and a file of the same bytes whose name
/// holds a backslash; in two further runs the unit's path
/// is the link, and a relative path at which a file stands in this process's working directory. An open that
/// followed the link would print the digest of the link's file, and one that took a relative path the digest
/// of that file. The scratch directory's name holds a quote, so the path on the line of a file that reads, and
/// on the line of one that does not, holds an escape. The two files of the same bytes have one digest: a
/// digest taken as the first word of `sha256sum`'s line for a named file would open with a backslash for the
/// name that holds one.
#[test]
fn a_named_path_that_is_absent_a_link_or_no_regular_file_reads_unread_and_the_other_lines_stand() {
    let scratch = Scratch::new("running-file-unread's");
    let (unit, installed) = written(&scratch, "unit", "the file at the unit's path\n");
    let (good, held) = written(&scratch, "good", "a kept file\n");
    let (slashed, same) = written(&scratch, "good\\name", "a kept file\n");
    assert_eq!(
        same, held,
        "a name that holds a backslash has the digest of its bytes"
    );
    let [absent, link, directory] =
        ["absent", "link", "directory"].map(|name| scratch.path().join(name));
    std::os::unix::fs::symlink(&good, &link).unwrap();
    fs::create_dir(&directory).unwrap();
    let (pid, own) = (std::process::id(), own_digest());
    let kept = [
        absent.clone(),
        link.clone(),
        directory.clone(),
        good.clone(),
        slashed.clone(),
    ];
    let ended = lines(&kept, twice(reply("active", pid, INVOCATION, &unit)));
    let expected = running(pid, &own)
        + &can_start("unit", &installed, &unit)
        + &unread("kept", "No such file or directory (os error 2)", &absent)
        + &unread("kept", "a symbolic link", &link)
        + &unread("kept", "not a regular file", &directory)
        + &can_start("kept", &held, &good)
        + &can_start("kept", &held, &slashed);
    assert_eq!(ended, (expected, 1));
    let relative = Path::new("Cargo.toml");
    assert!(
        relative.is_file(),
        "premise: a file stands at the relative path"
    );
    let units = [
        (link.as_path(), "a symbolic link"),
        (relative, "the path is not absolute"),
    ];
    for (unit, cause) in units {
        let ended = lines(
            std::slice::from_ref(&good),
            twice(reply("active", pid, INVOCATION, unit)),
        );
        let expected =
            running(pid, &own) + &unread("unit", cause, unit) + &can_start("kept", &held, &good);
        assert_eq!(ended, (expected, 1), "{cause}");
    }
}

/// STARTS-NOTHING-IT-NAMES: the word starts no file that it names. A script that writes a mark when it is
/// started is the file at the unit's path and a kept file. The case starts it once itself and reads the mark,
/// so the mark shows a start, and takes the mark away: the word then prints the script's digest twice, ends 0
/// and leaves no mark. The script names its mark between single quotes, with each quote of the path as
/// `'\''`, and the scratch directory's name holds one: a script that held the path as it is would end at the
/// shell's refusal of it, in the case's own start. The mark's name holds `@DIR@`, the fixture's placeholder,
/// as a temporary directory's name can, and the script's text is written as it stands: a write that put the
/// scratch path in the placeholder's place would leave a script that names a path the shell cannot create,
/// and the case's own start would fail.
#[test]
fn the_word_starts_no_file_that_it_names() {
    let scratch = Scratch::new("running-file-starts-none's");
    let mark = scratch.path().join("mark @DIR@");
    let quoted = mark.to_str().unwrap().replace('\'', "'\\''");
    let text = scratch.put("script.text", &format!("#!/bin/sh\n: > '{quoted}'\n"));
    let script = scratch.path().join("script");
    let digest = copied(&text, &script);
    fs::set_permissions(&script, fs::Permissions::from_mode(0o700)).unwrap();
    assert!(Command::new(&script).status().unwrap().success());
    assert!(
        mark.exists(),
        "premise: a start of the script writes its mark"
    );
    fs::remove_file(&mark).unwrap();
    let pid = std::process::id();
    let replies = twice(reply("active", pid, INVOCATION, &script));
    let ended = lines(std::slice::from_ref(&script), replies);
    assert!(!mark.exists(), "the word started a file that it names");
    let expected = running(pid, &own_digest())
        + &can_start("unit", &digest, &script)
        + &can_start("kept", &digest, &script);
    assert_eq!(ended, (expected, 0));
}

/// Two runs over one invocation and unchanged files print equal bytes, each file's line holds that file's own
/// digest, the kept files stand in the command line's order, a path is spelled in the escapes of
/// `escape_ascii`, and the word writes nothing. The two kept files are named against the order of their names,
/// and the name of the first holds a quote, as the scratch directory's does, so each line's path holds an
/// escape in its directory's part. The scratch directory is held to its entries, their modes, times and bytes
/// across both runs. A word that printed one digest for all, a time in a line or the kept files in sorted
/// order would print another text, and each reply holds the time of the unit's start.
#[test]
fn two_runs_print_equal_lines_in_the_command_line_s_order_and_write_nothing() {
    let scratch = Scratch::new("running-file-twice's");
    let (unit, installed) = written(&scratch, "unit", "the file at the unit's path\n");
    let (later, first) = written(&scratch, "kept-b's", "the kept file named first\n");
    let (earlier, second) = written(&scratch, "kept-a", "the kept file named second\n");
    let kept = [later, earlier];
    assert!(
        kept[0] > kept[1],
        "premise: the kept files are named against their order"
    );
    assert!(installed != first && first != second && second != installed);
    let pid = std::process::id();
    let dir = spelled(scratch.path());
    let expected = format!(
        "running invocation={INVOCATION} pid={pid} executable-sha256={}\n\
         can-start from=unit executable-sha256={installed} path={dir}/unit\n\
         can-start from=kept executable-sha256={first} path={dir}/kept-b\\'s\n\
         can-start from=kept executable-sha256={second} path={dir}/kept-a\n",
        own_digest()
    );
    let before = viewers::held_in_the_past(&scratch);
    let run = || lines(&kept, twice(reply("active", pid, INVOCATION, &unit)));
    let runs = [run(), run()];
    assert!(
        viewers::held(&scratch) == before,
        "a run changed the scratch directory"
    );
    assert_eq!(runs, [(expected.clone(), 0), (expected, 0)]);
}

/// The line the child writes on standard output ahead of the word's own text.
const STARTED: &str = "running_file::child runs the word";

/// Names the stream of [`refusing`] that the child takes as its standard output.
const REFUSING: &str = "KESTRIKE_RECONCILER_REFUSING";

/// The child process: over the files `unit` and `kept` of the scratch directory [`CHILD`] names, and two equal
/// replies that name this process as the unit's, it writes [`STARTED`], runs `running_file::word` and exits
/// with its status. Under [`REFUSING`] the word's standard output is that stream. It runs only where a case
/// started it ([`child_of`]); in any other run of the suite it returns at once.
#[test]
fn child() {
    let Some(scratch) = child_of("running_file::child") else {
        return;
    };
    let kept = [scratch.join("kept")];
    let unit = reply(
        "active",
        std::process::id(),
        INVOCATION,
        &scratch.join("unit"),
    );
    let mut replies = twice(unit).into_iter();
    println!("{STARTED}");
    if let Ok(named) = std::env::var(REFUSING) {
        use std::os::fd::AsRawFd;
        let streams = refusing().into_iter();
        let (_, stream, _) = { streams }.find(|(name, ..)| *name == named).unwrap();
        // SAFETY: `stream` and descriptor 1 are open descriptors of this process.
        assert_eq!(unsafe { libc::dup2(stream.as_raw_fd(), 1) }, 1);
    }
    let asked = || replies.next().expect("a third ask of the service manager");
    std::process::exit(i32::from(running_file::word(&kept, asked)));
}

/// The word ends 0 where every digest was read and standard output took the lines, and 1, behind the line that
/// names the stream, where standard output refused them: a device that takes no byte, a pipe whose reader has
/// gone and a descriptor opened for reading. Every file reads in each run, so the status 1 is the stream's
/// alone: a word that returned the status of its lines past the write would end 0 there.
#[test]
fn the_word_ends_0_with_its_lines_and_1_where_standard_output_refuses_them() {
    let scratch = Scratch::new("running-file-word");
    let (unit, installed) = written(&scratch, "unit", "the file at the unit's path\n");
    let (kept, held) = written(&scratch, "kept", "a kept file\n");
    let listed = can_start("unit", &installed, &unit) + &can_start("kept", &held, &kept);
    let run = |refusing: Option<&str>| {
        let mut child = Command::new("/proc/self/exe");
        child
            .args(["running_file::child", "--exact", "--nocapture"])
            .args(["--test-threads", "1"])
            .env(CHILD, scratch.path())
            .envs(refusing.map(|stream| (REFUSING, stream)))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let child = child.spawn().unwrap();
        let pid = child.id();
        let output = child.wait_with_output().unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let (_, printed) = stdout
            .split_once(&format!("{STARTED}\n"))
            .unwrap_or_else(|| panic!("the child ran no word: {stdout}"));
        (
            pid,
            (printed.to_owned(), stderr(&output), output.status.code()),
        )
    };
    let (pid, ended) = run(None);
    let expected = running(pid, &own_digest()) + &listed;
    assert_eq!(ended, (expected, String::new(), Some(0)));
    for (name, _, error) in refusing() {
        let (_, ended) = run(Some(name));
        let named = format!("kestrike-reconciler: standard output: {error}\n");
        assert_eq!(ended, (String::new(), named, Some(1)), "{name}");
    }
}
