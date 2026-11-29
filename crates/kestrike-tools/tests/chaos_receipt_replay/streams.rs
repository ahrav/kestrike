use std::fs::{self, File};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};

use super::{COPY, Tree, finished, waited};

fn refused_runs(tree: &Tree, count: usize) {
    for at in 0..count {
        tree.write(
            &format!("chaos/runs/r{at:03}/run.json"),
            "{\"system_build\": \"x\"}\n",
        );
    }
}

fn one_page_pipe() -> (OwnedFd, OwnedFd) {
    let mut fds = [0; 2];
    // SAFETY: `pipe2` writes two new descriptors into the two slots of `fds`.
    assert_eq!(unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) }, 0);
    // SAFETY: `pipe2` gives the caller exclusive ownership of both descriptors, which `from_raw_fd`
    // transfers to the two `OwnedFd` values.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    // SAFETY: `fcntl` with `F_SETPIPE_SZ` takes the pipe's descriptor and an integer.
    let size = unsafe { libc::fcntl(write.as_raw_fd(), libc::F_SETPIPE_SZ, 4096) };
    assert_eq!(size, 4096, "the pipe holds one page");
    (read, write)
}

fn queued(read: &OwnedFd) -> i32 {
    let mut count: libc::c_int = 0;
    // SAFETY: `FIONREAD` writes the count of queued bytes into `count`, a live integer.
    assert_eq!(
        unsafe { libc::ioctl(read.as_raw_fd(), libc::FIONREAD, &mut count) },
        0
    );
    count
}

#[test]
fn a_sigterm_while_an_output_stream_is_full_exits_143() {
    for stream in ["stdout", "stderr"] {
        let tree = Tree::new(COPY);
        let mut command = tree.command();
        let (read, write) = one_page_pipe();
        if stream == "stdout" {
            refused_runs(&tree, 100);
            command.stdout(Stdio::from(write));
        } else {
            let mut long = tree.tmp.join("missing");
            for _ in 0..17 {
                long.push("d".repeat(250));
            }
            command.env("TMPDIR", &long).stderr(Stdio::from(write));
        }
        let child = command.spawn().expect("the tool starts");
        drop(command);
        assert!(waited(|| queued(&read) > 0), "{stream} reaches its pipe");
        let held = queued(&read);
        std::thread::sleep(std::time::Duration::from_millis(200));
        assert_eq!(queued(&read), held, "{stream} waits on its undrained pipe");
        let tool = libc::pid_t::try_from(child.id()).expect("a process id fits pid_t");
        // SAFETY: `kill` takes two integers; `child` is held unreaped until `finished` waits for it, so
        // `tool` names the tool.
        assert_eq!(
            unsafe { libc::kill(tool, libc::SIGTERM) },
            0,
            "the signal is sent"
        );
        let run = finished(child);
        assert_eq!(run.code, Some(143), "{stream}: {run:?}");
        assert!(tree.left().is_empty(), "{:?}", tree.left());
        drop(read);
    }
}

fn limited(command: &mut Command, bytes: libc::rlim_t) {
    // SAFETY: between fork and `execve`, the closure calls the async-signal-safe `setrlimit` with a limit
    // on the closure's stack.
    unsafe {
        command.pre_exec(move || {
            let limit = libc::rlimit {
                rlim_cur: bytes,
                rlim_max: bytes,
            };
            if libc::setrlimit(libc::RLIMIT_FSIZE, &limit) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
}

#[test]
fn a_file_size_limit_refuses_the_copy_and_ends_a_full_output_file_with_exit_1() {
    let tree = Tree::new(COPY);
    tree.write("chaos/large", &"x".repeat(8192));
    let mut command = tree.command();
    limited(&mut command, 4096);
    let run = finished(command.spawn().expect("the tool starts"));
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""), "{run:?}");
    assert!(
        run.stdout.starts_with(
            "chaos-receipt-replay: cannot read chaos/project.yaml, chaos/ledger.json or chaos/: "
        ) && run.stdout.ends_with(": File too large (os error 27)\n")
            && run.stdout.lines().count() == 1,
        "{}",
        run.stdout
    );
    for limit in [None, Some(4096)] {
        let tree = Tree::new(COPY);
        refused_runs(&tree, 100);
        let out = tree.marked(".out");
        let mut command = tree.command();
        command.stdout(File::create(&out).expect("the output file is made"));
        if let Some(bytes) = limit {
            limited(&mut command, bytes);
        }
        let run = finished(command.spawn().expect("the tool starts"));
        assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""), "{limit:?}");
        let written = fs::metadata(&out).expect("the output file stands").len();
        match limit {
            Some(bytes) => assert_eq!(written, bytes, "the file stops at the limit"),
            None => assert!(written > 4096, "the refusals pass one page: {written}"),
        }
    }
}
