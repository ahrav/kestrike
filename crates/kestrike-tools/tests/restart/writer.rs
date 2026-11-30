//! [`executable`] confines a stand-in's descriptor for writing to a writer child, so a child that
//! another test thread forks from the test process cannot inherit it.
//!
//! `execve` refuses a file that some process holds open for writing (`ETXTBSY`). A child forked by
//! another test thread inherits the test process's descriptors and keeps a close-on-exec descriptor
//! until its own `execve`. A file the test process opened for writing can therefore be busy at its
//! start after the test process has closed it.

use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The longest run of the writer's child.
const LIMIT: Duration = Duration::from_secs(120);

/// The child's exit code where the write to the file fails.
const UNWRITTEN: i32 = 3;
/// The child's exit code where the change of the file's mode fails.
const UNCHANGED: i32 = 4;

/// `executable` puts `text` at `path` with mode 0755: the file is written, closed and made
/// executable so that no descriptor open for writing on it stands in the test process when a child
/// is forked. A child `/bin/sh` opens, writes, closes and changes the file, and this process opens
/// it at no moment of the call, so a fork of another test thread between the child's open and its
/// close inherits no descriptor of the file, and the file starts once `executable` returns.
///
/// The text is one argument of the child and the child's three streams are the null device, so the
/// child's end waits for no descriptor that a fork of another thread holds. The kernel's bound on
/// one argument bounds the text, at 128 KiB on Linux with 4 KiB pages. The child leads a process
/// group of its own and is waited for within [`LIMIT`].
///
/// # Panics
///
/// `executable` panics before it starts the child where [`waitable`] fails, and where the child
/// cannot start, which a text past the argument bound or with a NUL byte gives. It panics where
/// the child fails to write or to change the file, and where the child runs past [`LIMIT`]: then
/// the child's group is killed while the child stands unreaped, and the child is reaped.
pub(crate) fn executable(path: &Path, text: &str) {
    written(path, text, LIMIT, || ());
}

/// `written` is [`executable`] with the child's limit named, and with `midway` called once the
/// child has started and before it is waited for.
fn written(path: &Path, text: &str, limit: Duration, midway: impl FnOnce()) {
    use std::os::unix::process::CommandExt;
    let shown = path.display();
    if let Err(reason) = waitable() {
        panic!("{shown} is not written: {reason}");
    }
    let script = format!(
        "printf %s \"$2\" > \"$1\" || exit {UNWRITTEN}; /bin/chmod 755 \"$1\" || exit {UNCHANGED}"
    );
    let mut writer = Command::new("/bin/sh")
        .args(["-c", &script, "sh"])
        .arg(path)
        .arg(text)
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap_or_else(|error| panic!("{shown} is not written: the writer starts: {error}"));
    midway();
    let begun = Instant::now();
    let status = loop {
        if let Some(status) = writer.try_wait().expect("the writer is waited for") {
            break status;
        }
        if begun.elapsed() > limit {
            let group = -libc::pid_t::try_from(writer.id()).expect("a process id fits");
            // SAFETY: `kill` takes a process group and a signal number and touches no memory of
            // this process; the group's leader stands unreaped and SIGCHLD was waitable at the
            // start, so the group is the writer's while this thread is the leader's one waiter.
            let killed = unsafe { libc::kill(group, libc::SIGKILL) };
            let reaped = writer.wait();
            panic!(
                "{shown} is not written: the writer ran past {limit:?}; kill {killed}, wait {reaped:?}"
            );
        }
        std::thread::sleep(Duration::from_millis(1));
    };
    let failure = match status.code() {
        Some(0) => return,
        Some(UNWRITTEN) => "the write failed",
        Some(UNCHANGED) => "the change of its mode failed",
        _ => "the writer failed",
    };
    panic!("{shown} is not written: {failure}: {status}");
}

/// `waitable` rejects a `SIGCHLD` action with handler `SIG_IGN` or flag `SA_NOCLDWAIT` because the
/// kernel reaps children on exit in either case.
pub(crate) fn waitable() -> Result<(), String> {
    // SAFETY: all-zero bytes are a valid `sigaction`. With a null new action, `sigaction` preserves
    // the installed action and copies it into `current`, a local owned by the block.
    let current = unsafe {
        let mut current: libc::sigaction = std::mem::zeroed();
        if libc::sigaction(libc::SIGCHLD, std::ptr::null(), &mut current) != 0 {
            let error = std::io::Error::last_os_error();
            return Err(format!("the action of SIGCHLD cannot be read: {error}"));
        }
        current
    };
    if current.sa_sigaction == libc::SIG_IGN {
        Err("SIGCHLD is ignored, so the kernel reaps the child".to_owned())
    } else if current.sa_flags & libc::SA_NOCLDWAIT != 0 {
        Err("SIGCHLD carries SA_NOCLDWAIT, so the kernel reaps the child".to_owned())
    } else {
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod cases {
    use std::fs::{self, File};
    use std::io::{self, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    use std::path::Path;
    use std::process::{Command, ExitStatus, Stdio};
    use std::time::Duration;

    use kestrike_tools::temp_dir::make_temp_dir;

    use super::super::{Start, bounded, started_again};
    use super::{LIMIT, executable, written};

    /// The cases identify a run of the stand-in by its exit code 7.
    const TEXT: &str = "#!/bin/sh\nexit 7\n";

    /// The longest run of a case's restarted test executable.
    const RESTART: Duration = Duration::from_secs(300);

    /// `Holder` models another test thread's child between `fork` and `execve`. The child exits
    /// when the release pipe closes.
    struct Holder {
        id: libc::pid_t,
        release: Option<io::PipeWriter>,
    }

    impl Holder {
        fn forked() -> Self {
            let (wait, release) = io::pipe().expect("the pipe is made");
            let (wait_fd, release_fd) = (wait.as_raw_fd(), release.as_raw_fd());
            // SAFETY: after `fork`, the child makes async-signal-safe calls alone until its
            // `_exit`.
            let id = unsafe { libc::fork() };
            if id == 0 {
                // SAFETY: `close`, `read` and `_exit` are async-signal-safe. The descriptors are
                // the child's inherited copies, the byte is on its own stack, and `_exit` ends the
                // child ahead of the exit handlers it inherited.
                unsafe {
                    libc::close(release_fd);
                    let mut byte = 0u8;
                    while libc::read(wait_fd, (&raw mut byte).cast(), 1) < 0
                        && io::Error::last_os_error().raw_os_error() == Some(libc::EINTR)
                    {
                    }
                    libc::_exit(0);
                }
            }
            assert!(
                id > 0,
                "the holder is forked: {}",
                io::Error::last_os_error()
            );
            Self {
                id,
                release: Some(release),
            }
        }

        /// `released` verifies that the holder survived the start, then releases and reaps it.
        fn released(mut self) {
            let mut status = 0;
            // SAFETY: `waitpid` writes the status into a local of this frame; the holder is this
            // process's child and stands unreaped.
            let running = unsafe { libc::waitpid(self.id, &mut status, libc::WNOHANG) };
            assert_eq!(running, 0, "the holder stood across the start");
            drop(self.release.take());
            // SAFETY: `waitpid` writes the status into the same local; the holder still stands
            // unreaped, since the wait before this one found it running.
            let reaped = unsafe { libc::waitpid(self.id, &mut status, 0) };
            assert_eq!(reaped, self.id, "{}", io::Error::last_os_error());
            assert!(
                libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
                "the holder ended with {status:#x}"
            );
        }
    }

    impl Drop for Holder {
        fn drop(&mut self) {
            if let Some(release) = self.release.take() {
                drop(release);
                // SAFETY: `waitpid` accepts a null status pointer and discards the status; the
                // holder is this process's child and stands unreaped.
                unsafe { libc::waitpid(self.id, std::ptr::null_mut(), 0) };
            }
        }
    }

    fn start(file: &Path) -> io::Result<ExitStatus> {
        Command::new(file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    }

    /// `write` must invoke the callback during the write, before returning.
    fn started_under_a_fork(
        file: &Path,
        write: impl FnOnce(&mut dyn FnMut()),
    ) -> io::Result<ExitStatus> {
        let mut holder = None;
        write(&mut || holder = Some(Holder::forked()));
        let holder = holder.expect("the write called for its fork");
        let started = start(file);
        holder.released();
        started
    }

    fn shown(started: io::Result<ExitStatus>) -> Result<Option<i32>, Option<i32>> {
        started
            .map(|status| status.code())
            .map_err(|error| error.raw_os_error())
    }

    fn window(place: &Path) {
        let here = place.join("written-here");
        let busy = started_under_a_fork(&here, |fork| {
            let mut file = File::create(&here).expect("the file opens");
            file.write_all(TEXT.as_bytes())
                .expect("the text is written");
            fork();
            drop(file);
            fs::set_permissions(&here, fs::Permissions::from_mode(0o755))
                .expect("the file is made executable");
        });
        assert_eq!(shown(busy), Err(Some(libc::ETXTBSY)));
        assert_eq!(
            shown(start(&here)),
            Ok(Some(7)),
            "the same file starts once the holder has ended"
        );
        let by_child = place.join("written-by-the-child");
        let started = started_under_a_fork(&by_child, |fork| written(&by_child, TEXT, LIMIT, fork));
        assert_eq!(shown(started), Ok(Some(7)));
    }

    const WINDOW: &str = "restart::writer::cases::a_fork_during_the_write_busies_a_file_this_process_wrote_and_not_one_the_writer_wrote";
    const WINDOW_AT: &str = "KESTRIKE_TOOLS_WRITER_WINDOW";

    /// The forked child inherits the parent's writable descriptor, so `start` fails with `ETXTBSY`
    /// after the parent closes its copy and succeeds after the child exits. With [`written`], only
    /// the writer child holds the file's writable descriptor: the fork falls between that child's
    /// start and the wait for it, and `start` succeeds while the forked child remains alive. A
    /// dedicated test process isolates descriptor inheritance from the other cases.
    #[test]
    fn a_fork_during_the_write_busies_a_file_this_process_wrote_and_not_one_the_writer_wrote() {
        if let Some(place) = started_again(WINDOW_AT) {
            window(&place);
            return;
        }
        let mut command = Command::new(std::env::current_exe().expect("the test executable"));
        command.args(["--exact", WINDOW, "--nocapture", "--test-threads", "1"]);
        let start = Start::of(&mut command, WINDOW_AT);
        passed("the window", &start, bounded(command, RESTART));
    }

    fn passed(arm: &str, start: &Start, output: std::process::Output) {
        let stdout = String::from_utf8_lossy(&output.stdout);
        let shown = format!(
            "{arm}: {}\n{stdout}{}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.status.success(), "{shown}");
        assert!(stdout.contains("1 passed"), "{shown}");
        assert!(start.taken(), "{shown}");
    }

    const REAPED: &str =
        "restart::writer::cases::a_stand_in_is_not_written_where_the_kernel_reaps_the_writer";
    const REAPED_AT: &str = "KESTRIKE_TOOLS_WRITER_REAPED";

    fn reaped(place: &Path) {
        let arm = place
            .file_name()
            .and_then(std::ffi::OsStr::to_str)
            .expect("the directory is named by the arm");
        let file = place.join("stand-in");
        let ignored = crate::fis_support::window::ignores(libc::SIGCHLD);
        let ended = std::panic::catch_unwind(|| executable(&file, TEXT));
        match (arm, ended) {
            ("ignored", Err(payload)) => {
                assert!(ignored, "the window starts with SIGCHLD ignored");
                let message = payload
                    .downcast_ref::<String>()
                    .expect("the panic carries a formatted message");
                assert_eq!(
                    *message,
                    format!(
                        "{} is not written: SIGCHLD is ignored, so the kernel reaps the child",
                        file.display()
                    )
                );
                let found = fs::symlink_metadata(&file).map_err(|error| error.kind());
                assert_eq!(found.err(), Some(io::ErrorKind::NotFound), "no child wrote");
            }
            ("waitable", Ok(())) => {
                assert!(!ignored, "the window starts with SIGCHLD at its default");
                let mode = fs::metadata(&file).expect("the file stands").permissions();
                assert_eq!(mode.mode() & 0o7777, 0o755);
                assert_eq!(fs::read_to_string(&file).expect("the file reads"), TEXT);
                assert_eq!(shown(start(&file)), Ok(Some(7)));
            }
            (arm, ended) => panic!("{arm}: {:?}", ended.map_err(|_| "a panic")),
        }
    }

    /// Under an ignored SIGCHLD `executable` reports automatic reaping as the reason for its
    /// panic, and the path remains absent. Under the default action the same call leaves the text
    /// at mode 0755, and the file starts.
    #[test]
    fn a_stand_in_is_not_written_where_the_kernel_reaps_the_writer() {
        if let Some(place) = started_again(REAPED_AT) {
            reaped(&place);
            return;
        }
        for (arm, option) in [
            ("ignored", "--ignore-signal=CHLD"),
            ("waitable", "--default-signal=CHLD"),
        ] {
            let mut command = Command::new("/usr/bin/env");
            command
                .arg(option)
                .arg(std::env::current_exe().expect("the test executable"))
                .args(["--exact", REAPED, "--nocapture", "--test-threads", "1"]);
            let start = Start::named(&mut command, REAPED_AT, arm);
            passed(arm, &start, bounded(command, RESTART));
        }
    }

    /// A FIFO with no reader blocks the child's open of the file. Past the limit the writer kills
    /// and reaps the child, and its panic names the file, the limit and the child's end.
    #[test]
    fn a_writer_past_its_limit_is_killed_reaped_and_named() {
        let parent = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let scratch =
            make_temp_dir("kestrike-tools-restart-writer-", parent).expect("the directory is made");
        let fifo = scratch.join("fifo");
        let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes())
            .expect("a scratch path holds no NUL");
        // SAFETY: `mkfifo` reads the NUL-terminated path, which outlives the call.
        let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
        assert_eq!(made, 0, "{}", io::Error::last_os_error());
        let limit = Duration::from_millis(300);
        let payload = std::panic::catch_unwind(|| written(&fifo, TEXT, limit, || ()))
            .expect_err("the child runs past its limit");
        let message = payload
            .downcast_ref::<String>()
            .expect("the panic carries a formatted message");
        assert_eq!(
            *message,
            format!(
                "{} is not written: the writer ran past 300ms; kill 0, wait \
                 Ok(ExitStatus(unix_wait_status(9)))",
                fifo.display()
            )
        );
        let kind = fs::symlink_metadata(&fifo).expect("the FIFO stands");
        assert!(kind.file_type().is_fifo() && kind.permissions().mode() & 0o7777 == 0o600);
        fs::remove_dir_all(&scratch).expect("the directory is removed");
    }
}
