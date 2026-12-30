use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Output, Stdio};

use super::{read_as, settled, temp_root, write_new};
use crate::process::{Interrupt, Interrupted};
use crate::text::Text;

/// `collected` starts `command` with standard input inherited and both output streams piped, as a
/// Git step starts, and reads it as the step does.
fn collected(command: &mut Command) -> io::Result<Output> {
    let child = command
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    super::collected(child)
}

fn failed_output() -> Output {
    Output {
        status: ExitStatus::from_raw(1 << 8),
        stdout: Vec::new(),
        stderr: b"fatal\n".to_vec(),
    }
}

#[test]
fn a_signal_recorded_by_the_end_of_a_capture_takes_precedence_over_a_failed_git_step() {
    let interrupt = Interrupt::new();
    interrupt.record(libc::SIGTERM);
    assert!(matches!(
        settled(Ok(failed_output()), &interrupt),
        Err(Interrupted(libc::SIGTERM))
    ));
    assert!(matches!(
        settled(Err(io::Error::other("read")), &interrupt),
        Err(Interrupted(libc::SIGTERM))
    ));
    let quiet = Interrupt::new();
    let done = settled(Ok(failed_output()), &quiet)
        .expect("no signal is recorded")
        .expect("the capture succeeded");
    assert_eq!(done.code, 1);
    assert_eq!(done.stderr, b"fatal\n");
}

#[test]
fn a_whole_step_returns_both_pipes_past_their_buffers_and_the_exit_code() {
    let script = "head -c 300000 /dev/zero; head -c 200000 /dev/zero >&2; exit 3";
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]);
    let output = collected(&mut command).expect("the child runs");
    assert_eq!(output.stdout.len(), 300_000);
    assert_eq!(output.stderr.len(), 200_000);
    assert_eq!(output.status.code(), Some(3));
    let empty = crate::paths::tests::Scratch::new("red-green-no-git");
    let env = vec![(OsString::from("PATH"), empty.0.clone().into_os_string())];
    let missing = super::git_whole(&env, &["status"], Some(&empty.0));
    let missing = missing.err().expect("no entry holds git");
    assert_eq!(missing.raw_os_error(), Some(libc::ENOENT));
}

/// `collected_within` is what `collected` returns for `command`, read from a thread of its own, and
/// fails the case where it returns nothing within 30 s.
fn collected_within(mut command: Command) -> io::Result<Output> {
    let (send, done) = std::sync::mpsc::channel();
    std::thread::spawn(move || send.send(collected(&mut command)));
    done.recv_timeout(std::time::Duration::from_secs(30))
        .expect("the step returns within 30 s")
}

/// The child exits while a process it left holds standard error open until the child's process
/// entry is gone. The step reaps the child while the pipe is still open, so the holder ends, and the
/// step then reads what the holder wrote.
#[test]
fn a_whole_step_reaps_its_child_while_another_process_holds_a_pipe() {
    let script = "echo out; echo err >&2; pid=$$\n\
        (exec >/dev/null; while [ -e /proc/$pid ]; do sleep 0.05; done; echo late >&2) &\n\
        exit 4";
    let mut command = Command::new("/bin/sh");
    command.args(["-c", script]);
    let output = collected_within(command).expect("the child runs");
    assert_eq!(output.status.code(), Some(4));
    assert_eq!(output.stdout, b"out\n");
    assert_eq!(output.stderr, b"err\nlate\n");
}

/// The child's first write to standard output takes its bytes from an address outside its memory
/// and fails, which can leave the pipe readable with no byte in it. The step goes on reading
/// standard error, which the child then fills past the pipe's buffer.
#[test]
fn a_whole_step_reads_on_past_a_pipe_that_is_readable_and_empty() {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "head -c 200000 /dev/zero >&2; exit 3"]);
    // SAFETY: the closure runs in the forked child ahead of its exec and calls `write` alone, which is
    // async-signal-safe. The kernel refuses the address 1 with `EFAULT` and reads no memory there.
    unsafe {
        command.pre_exec(|| {
            let wrote = libc::write(1, std::ptr::without_provenance(1), 4096);
            if wrote == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::EFAULT) {
                Ok(())
            } else {
                Err(io::Error::other("the write from a bad address succeeded"))
            }
        });
    }
    let output = collected_within(command).expect("the child runs");
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(output.stdout, b"");
    assert_eq!(output.stderr.len(), 200_000);
}

#[test]
fn the_temporary_root_is_tmpdir_when_set_and_not_empty() {
    assert_eq!(temp_root(None), PathBuf::from("/tmp"));
    assert_eq!(temp_root(Some(OsString::new())), PathBuf::from("/tmp"));
    assert_eq!(
        temp_root(Some(OsString::from("/scratch/t"))),
        PathBuf::from("/scratch/t")
    );
}

/// The modes are written as `stat` gives them, with the file type's bits, and each expected text is
/// worked by hand: the owner and the four octal digits of the permission bits of each entry, the mark
/// of an entry that is the judging ID's own and closed to its group and other users, the judging ID,
/// and the overflow sentence only for an owner that is neither the judging ID nor root's. The sentence
/// names root among the unmapped owners where root is shown to be unmapped, and the account of the ID
/// where it is not, as on a host with no user namespace, whose account `nobody` holds that ID.
#[test]
fn the_reading_of_a_refused_directory_gives_each_owner_and_mode_and_says_what_an_overflow_owner_is()
{
    let entry = |name: &str, owner: u32, mode: u32| (Text::from(name), owner, mode);
    let unmapped = "; 65534 is the kernel's overflow id, which each owner that this process's user \
                    namespace leaves unmapped reads as, root among them";
    let account = "; 65534 is the kernel's overflow id, which the account of that id and each owner \
                   that this process's user namespace leaves unmapped read as";
    let unmapped_root = [
        entry("/home", 65534, 0o040_755),
        entry("/home/u/.cargo", 2000, 0o040_755),
        entry("/home/u/.cargo/config.toml", 2000, 0o100_644),
    ];
    let three = "; /home reads as owned by the user id 65534 at mode 0755, /home/u/.cargo as owned \
                 by the user id 2000 at mode 0755 (no fault of its own: the way to it has one) \
                 and /home/u/.cargo/config.toml as owned by the user id 2000 at mode 0644 (no \
                 fault of its own: the way to it has one), and your user id is 2000";
    assert_eq!(
        read_as(&unmapped_root, 2000, Some((65534, true))),
        Text::from(format!("{three}{unmapped}"))
    );
    assert_eq!(
        read_as(&unmapped_root, 2000, Some((65534, false))),
        Text::from(format!("{three}{account}"))
    );
    assert_eq!(read_as(&unmapped_root, 2000, None), Text::from(three));
    assert_eq!(
        read_as(&unmapped_root, 2000, Some((65533, true))),
        Text::from(three)
    );
    let own = [entry("/x", 65534, 0o041_777), entry("/y", 0, 0o040_775)];
    assert_eq!(
        read_as(&own, 65534, Some((65534, true))),
        Text::from(
            "; /x reads as owned by the user id 65534 at mode 1777 and /y as owned by the user id \
             0 at mode 0775, and your user id is 65534"
        )
    );
    assert_eq!(
        read_as(&own[1..], 1000, Some((0, false))),
        Text::from("; /y reads as owned by the user id 0 at mode 0775, and your user id is 1000")
    );
    assert_eq!(
        read_as(&[entry("/w/.cargo", 1000, 0o040_700)], 1000, None),
        Text::from(
            "; /w/.cargo reads as owned by the user id 1000 at mode 0700 (no fault of its own: \
             the way to it has one), and your user id is 1000"
        )
    );
    assert_eq!(read_as(&[], 2000, Some((65534, true))), Text::new());
}

#[test]
fn a_new_file_whose_close_fails_returns_the_close_error() {
    let scratch = tempfile_dir();
    let path = scratch.join("receipt.json");
    let closed = write_new(&path, b"{}\n", |file| {
        drop(file);
        Err(io::Error::other("close failed"))
    });
    assert_eq!(
        closed.expect_err("the close fails").to_string(),
        "close failed"
    );
    assert_eq!(fs::read(&path).expect("the file stands"), b"{}\n");
    let again = write_new(&path, b"x", crate::fixtures::close);
    assert_eq!(
        again.expect_err("the name is taken").kind(),
        io::ErrorKind::AlreadyExists
    );
    assert_eq!(fs::read(&path).expect("the file stands"), b"{}\n");
    write_new(&scratch.join("other"), b"y", crate::fixtures::close).expect("a new name is written");
    fs::remove_dir_all(&scratch).expect("the scratch directory goes");
}

fn tempfile_dir() -> PathBuf {
    let parent = std::env::var_os("TMPDIR").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
    crate::temp_dir::make_temp_dir("red-green-run-tests-", &parent).expect("a scratch directory")
}

/// A Git step whose working directory does not exist fails with the system's error for that
/// directory, and no `git` of the two `PATH` entries runs. The control gives a directory that
/// exists, and the first entry's `git` runs there.
#[test]
fn a_git_step_in_a_missing_directory_fails_with_its_error_and_runs_no_candidate() {
    let scratch = crate::paths::tests::Scratch::new("red-green-missing-cwd");
    let entries = [scratch.0.join("one"), scratch.0.join("two")];
    for entry in &entries {
        fs::create_dir(entry).expect("the entry is made");
        let text = "#!/bin/sh\necho ran > \"${0%/*}/ran\"\nprintf '%s' \"$PWD\"\n";
        crate::fixtures::tests::script(&entry.join("git"), text);
    }
    let path = std::env::join_paths(&entries).expect("the entries join");
    let env = vec![(OsString::from("PATH"), path)];
    let ran = || entries.clone().map(|entry| entry.join("ran").exists());
    let missing = scratch.0.join("missing");
    let failed = super::git_whole(&env, &["status"], Some(&missing))
        .err()
        .expect("the step fails");
    assert_eq!(failed.raw_os_error(), Some(libc::ENOENT));
    assert_eq!(failed.kind(), io::ErrorKind::NotFound);
    assert_eq!(failed.to_string(), "No such file or directory (os error 2)");
    assert_eq!(ran(), [false, false]);
    let done = super::git_whole(&env, &["status"], Some(&scratch.0)).expect("the step runs");
    assert_eq!(done.code, 0);
    assert_eq!(ran(), [true, false]);
    let here = fs::canonicalize(&scratch.0).expect("the scratch directory resolves");
    let printed = <std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(&done.stdout);
    assert_eq!(
        fs::canonicalize(printed).expect("the printed directory resolves"),
        here,
        "the step runs in the directory it was given"
    );
}
