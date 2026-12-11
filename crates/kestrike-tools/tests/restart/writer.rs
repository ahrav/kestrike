//! The forked holder retains the descriptors it inherits until the release pipe closes.

mod cases {
    use std::fs::{self, File};
    use std::io::{self, Write};
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::path::Path;
    use std::process::{Command, ExitStatus, Stdio};
    use std::time::{Duration, Instant};

    use super::super::{Start, bounded, started_again};
    use crate::stand_in::{LIMIT, executable, install, install_with, waitable};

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
                // the child's inherited copies and the byte is on its own stack. On this path
                // `last_os_error` reads `errno` and allocates nothing. `_exit` bypasses inherited
                // exit handlers.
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

        /// `release` records whether `Holder` still owes a wait. Taking `release` makes
        /// subsequent `reap` calls return `None`.
        fn reap(&mut self) -> Option<libc::c_int> {
            drop(self.release.take()?);
            let mut status = 0;
            loop {
                // SAFETY: `waitpid` writes the status into a local of this frame; the holder is
                // this process's child and stands unreaped while `release` is held.
                let reaped = unsafe { libc::waitpid(self.id, &mut status, 0) };
                if reaped == self.id {
                    return Some(status);
                }
                if io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                    return None;
                }
            }
        }

        /// `released` verifies that the holder survived the start, then releases and reaps it.
        fn released(mut self) {
            let id = libc::id_t::try_from(self.id).expect("a process id is positive");
            // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` fills through a
            // pointer to a local. `WNOHANG` returns at once and `WNOWAIT` leaves the holder
            // waitable, so `si_pid` reads 0 for a running holder.
            let running = unsafe {
                let mut info: libc::siginfo_t = std::mem::zeroed();
                let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
                libc::waitid(libc::P_PID, id, &mut info, options) == 0 && info.si_pid() == 0
            };
            let status = self.reap();
            assert!(running, "the holder stood across the start");
            assert_eq!(status, Some(0), "the released holder exits 0");
        }
    }

    impl Drop for Holder {
        fn drop(&mut self) {
            self.reap();
        }
    }

    fn start(file: &Path) -> io::Result<ExitStatus> {
        Command::new(file)
            .env_clear()
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
    }

    fn shown(started: io::Result<ExitStatus>) -> Result<Option<i32>, Option<i32>> {
        started
            .map(|status| status.code())
            .map_err(|error| error.raw_os_error())
    }

    fn refusal(ended: std::thread::Result<()>) -> String {
        let payload = ended.expect_err("the writer panics");
        let message = payload.downcast_ref::<String>();
        message
            .expect("the panic carries a formatted message")
            .clone()
    }

    fn absent(path: &Path) -> bool {
        fs::symlink_metadata(path)
            .map_err(|error| error.kind())
            .err()
            == Some(io::ErrorKind::NotFound)
    }

    fn written(path: &Path) {
        let found = fs::symlink_metadata(path).expect("the file stands");
        assert!(found.is_file(), "{}", path.display());
        assert_eq!(found.permissions().mode() & 0o7777, 0o755);
        assert_eq!(fs::read_to_string(path).expect("the file reads"), TEXT);
    }

    /// The start directory's name identifies `arm` to the restarted process.
    fn restarted(case: &str, variable: &str, arm: &str, options: &[&str]) {
        let mut command = Command::new("/usr/bin/env");
        command
            .args(options)
            .arg(std::env::current_exe().expect("the test executable"))
            .args(["--exact", case, "--nocapture", "--test-threads", "1"]);
        let start = Start::named(&mut command, variable, arm);
        let limit = if case == DIAGNOSTIC {
            Duration::from_secs(30)
        } else {
            RESTART
        };
        let output = bounded(command, limit);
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

    fn arm(place: &Path) -> &str {
        let name = place.file_name().and_then(std::ffi::OsStr::to_str);
        name.expect("the directory is named by the arm")
    }

    fn window(place: &Path) {
        let here = place.join("written-here");
        let mut file = File::create(&here).expect("the file opens");
        file.write_all(TEXT.as_bytes())
            .expect("the text is written");
        let holder = Holder::forked();
        drop(file);
        fs::set_permissions(&here, fs::Permissions::from_mode(0o755))
            .expect("the file is made executable");
        let busy = shown(start(&here));
        holder.released();
        assert_ne!(
            busy,
            Ok(Some(7)),
            "this kernel starts a file that is held open for writing, so the case cannot show \
             the window"
        );
        assert_eq!(busy, Err(Some(libc::ETXTBSY)));
        assert_eq!(
            shown(start(&here)),
            Ok(Some(7)),
            "the same file starts once the holder has ended"
        );

        let by_child = place.join("written-by-the-child");
        let mut holder = None;
        install(&by_child, TEXT.as_bytes(), 0o755, |_| {
            holder = Some(Holder::forked())
        })
        .expect("the writer installs the fixture");
        let free = shown(start(&by_child));
        holder.expect("the holder is forked").released();
        assert_eq!(free, Ok(Some(7)));
    }

    const WINDOW: &str = "restart::writer::cases::a_fork_during_the_write_busies_a_file_this_process_wrote_and_not_one_the_writer_wrote";
    const WINDOW_AT: &str = "KESTRIKE_TOOLS_WRITER_WINDOW";

    #[test]
    fn a_fork_during_the_write_busies_a_file_this_process_wrote_and_not_one_the_writer_wrote() {
        match started_again(WINDOW_AT) {
            Some(place) => window(&place),
            None => restarted(WINDOW, WINDOW_AT, "window", &[]),
        }
    }

    /// A `waitid` for any child fails with `ECHILD` in a process that has no child, running or
    /// unreaped. `WNOWAIT` leaves a child it finds waitable.
    fn childless() -> bool {
        // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` fills through a pointer
        // to a local that lives across the call.
        let waited = unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            let options = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
            libc::waitid(libc::P_ALL, 0, &mut info, options)
        };
        waited == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ECHILD)
    }

    fn reaped(place: &Path) {
        let file = place.join("stand-in");
        let ignored = crate::fis_support::window::ignores(libc::SIGCHLD);
        if arm(place) == "ignored" {
            assert!(ignored, "the window starts with SIGCHLD ignored");
            let message = refusal(std::panic::catch_unwind(|| executable(&file, TEXT)));
            let reason = "SIGCHLD is ignored, so the kernel reaps the child";
            assert_eq!(
                message,
                format!("{} is not written: {reason}", file.display())
            );
            assert!(childless(), "the refused writer started no child");
            assert!(absent(&file), "no child wrote");
            return;
        }
        assert!(!ignored, "the window starts with SIGCHLD at its default");
        assert_eq!(
            std::env::var("SHELLOPTS").as_deref(),
            Ok("noexec"),
            "the window carries a shell option under which a shell runs no command"
        );
        executable(&file, TEXT);
        written(&file);
        assert_eq!(shown(start(&file)), Ok(Some(7)));
        std::env::set_current_dir(place).expect("the working directory changes");
        executable(Path::new("--help"), TEXT);
        written(&place.join("--help"));
    }

    const REAPED: &str =
        "restart::writer::cases::a_stand_in_is_not_written_where_the_kernel_reaps_the_writer";
    const REAPED_AT: &str = "KESTRIKE_TOOLS_WRITER_REAPED";

    /// An ignored SIGCHLD makes the kernel reap the writer's child, so `executable` refuses ahead
    /// of spawning. The default SIGCHLD disposition provides the control.
    #[test]
    fn a_stand_in_is_not_written_where_the_kernel_reaps_the_writer() {
        match started_again(REAPED_AT) {
            Some(place) => reaped(&place),
            None => {
                restarted(REAPED, REAPED_AT, "ignored", &["--ignore-signal=CHLD"]);
                let options = ["--default-signal=CHLD", "SHELLOPTS=noexec"];
                restarted(REAPED, REAPED_AT, "default", &options);
            }
        }
    }

    fn refused(place: &Path) {
        let below = place.join("missing/stand-in");
        let error = install(&below, TEXT.as_bytes(), 0o755, |_| {
            panic!("unexpected child")
        })
        .expect_err("the parent directory is missing");
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(absent(&place.join("missing")));
        let file = place.join("stand-in");
        let error = install_with(&file, b"", 0o755, "a\0b", LIMIT, |_| {
            panic!("unexpected child")
        })
        .expect_err("the writer command contains NUL");
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
        assert!(childless());
        assert!(absent(&file));
        assert_eq!(fs::read_dir(place).unwrap().count(), 0);

        use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
        fs::write(&file, b"kept").unwrap();
        let parent = File::open(place).unwrap();
        parent
            .set_times(fs::FileTimes::new().set_modified(std::time::UNIX_EPOCH))
            .unwrap();
        let saved = getrlimit(Resource::Fsize);
        setrlimit(
            Resource::Fsize,
            Rlimit {
                current: Some(4),
                ..saved
            },
        )
        .unwrap();
        let too_large = install(&file, b"long!", 0o755, |_| panic!("unexpected child"));
        assert_eq!(too_large.unwrap_err().raw_os_error(), Some(libc::EFBIG));
        assert_eq!(fs::read(&file).unwrap(), b"kept");
        assert_eq!(
            parent.metadata().unwrap().modified().unwrap(),
            std::time::UNIX_EPOCH
        );
        install(&file, b"fits", 0o755, |_| {}).unwrap();
        setrlimit(Resource::Fsize, saved).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"fits");
        assert_eq!(fs::read_dir(place).unwrap().count(), 1);
    }

    const REFUSED: &str =
        "restart::writer::cases::a_write_that_fails_and_a_writer_that_cannot_start_are_named";
    const REFUSED_AT: &str = "KESTRIKE_TOOLS_WRITER_REFUSED";

    #[test]
    fn a_write_that_fails_and_a_writer_that_cannot_start_are_named() {
        match started_again(REFUSED_AT) {
            Some(place) => refused(&place),
            None => restarted(REFUSED, REFUSED_AT, "refused", &["--default-signal=XFSZ"]),
        }
    }

    fn fifo(place: &Path) -> std::path::PathBuf {
        let fifo = place.join("fifo");
        let name = std::ffi::CString::new(fifo.as_os_str().as_encoded_bytes())
            .expect("a scratch path holds no NUL");
        // SAFETY: `mkfifo` reads the NUL-terminated path, which outlives the call.
        let made = unsafe { libc::mkfifo(name.as_ptr(), 0o600) };
        assert_eq!(made, 0, "{}", io::Error::last_os_error());
        fifo
    }

    /// The script exits with status 97 if the procfs read fails or 98 if the environment is
    /// nonempty. Otherwise, the script stops itself.
    const STOPS_WHEN_EMPTY: &str =
        "env=$(/bin/cat /proc/$$/environ) || exit 97; [ -z \"$env\" ] || exit 98; kill -STOP $$";

    fn limited(place: &Path) {
        super::super::own_proc();
        let file = place.join("stand-in");
        fs::write(&file, b"kept").unwrap();
        assert!(std::env::var_os(LIMITED_AT).is_some());
        let limit = Duration::from_millis(300);
        let error = install_with(
            &file,
            TEXT.as_bytes(),
            0o755,
            STOPS_WHEN_EMPTY,
            limit,
            |_| {},
        )
        .expect_err("the stopped writer needs to be killed");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut, "{error}");
        assert!(error.to_string().contains("unix_wait_status(9)"), "{error}");
        assert!(childless(), "the killed writer is reaped");
        assert_eq!(fs::read(&file).unwrap(), b"kept");
        assert_eq!(fs::read_dir(place).unwrap().count(), 1);
    }

    const LIMITED: &str =
        "restart::writer::cases::a_writer_past_its_limit_is_killed_reaped_and_named";
    const LIMITED_AT: &str = "KESTRIKE_TOOLS_WRITER_LIMITED";

    #[test]
    fn a_writer_past_its_limit_is_killed_reaped_and_named() {
        match started_again(LIMITED_AT) {
            Some(place) => limited(&place),
            None => restarted(LIMITED, LIMITED_AT, "limited", &[]),
        }
    }

    const DIAGNOSTIC: &str = "restart::writer::cases::a_failed_writer_reports_bounded_stderr_while_an_inheriting_fork_lives";
    const DIAGNOSTIC_AT: &str = "KESTRIKE_TOOLS_WRITER_DIAGNOSTIC";

    #[test]
    fn a_failed_writer_reports_bounded_stderr_while_an_inheriting_fork_lives() {
        let Some(place) = started_again(DIAGNOSTIC_AT) else {
            return restarted(DIAGNOSTIC, DIAGNOSTIC_AT, "diagnostic", &[]);
        };
        let leaf = place.join("stand-in");
        let rows = [
            (
                "printf 'writer message:' >&2; exit 7",
                "writer message:".to_owned(),
            ),
            (
                "{ printf 'writer message:'; printf '%16384s' .; printf 'over the limit'; } >&2; exit 7",
                format!(
                    "writer message:{}",
                    " ".repeat(16 * 1024 - "writer message:".len())
                ),
            ),
        ];
        for (script, expected) in rows {
            let mut holder = None;
            let error = install_with(&leaf, b"", 0o755, script, LIMIT, |_| {
                holder = Some(Holder::forked());
            })
            .expect_err("the writer exits with status 7");
            holder.expect("the inheriting fork ran").released();
            assert!(childless());
            assert_eq!(error.kind(), io::ErrorKind::Other);
            let text = error.to_string();
            let diagnostic = text
                .strip_prefix("writer ended with exit status: 7: ")
                .expect("the exit status is reported");
            assert_eq!(diagnostic, expected);
            assert_eq!(fs::read_dir(&place).unwrap().count(), 0);
        }
    }

    fn held(place: &Path) {
        let fifo = fifo(place);
        let script = format!("exec 3< {}", super::super::shell_word(&fifo));
        install_with(
            &place.join("stand-in"),
            TEXT.as_bytes(),
            0o755,
            &script,
            LIMIT,
            |_| {
                File::create_new(place.join("started")).expect("the marker is made");
            },
        )
        .expect("the writer returns");
    }

    fn runs(needle: &[u8]) -> bool {
        let entries = fs::read_dir("/proc").expect("procfs is mounted");
        entries.filter_map(Result::ok).any(|entry| {
            fs::read(entry.path().join("cmdline")).is_ok_and(|cmdline| {
                let mut windows = cmdline.windows(needle.len());
                windows.any(|window| window == needle)
            })
        })
    }

    const HELD: &str =
        "restart::writer::cases::a_writer_held_at_its_open_ends_with_its_caller_s_process_group";
    const HELD_AT: &str = "KESTRIKE_TOOLS_WRITER_HELD";

    /// The caller's process group includes its writer, which a FIFO blocks. The writer's command
    /// line holds the FIFO's path, which shows the writer running before the kill of that group
    /// and gone after it.
    #[test]
    fn a_writer_held_at_its_open_ends_with_its_caller_s_process_group() {
        if let Some(place) = started_again(HELD_AT) {
            return held(&place);
        }
        waitable().expect("the caller can be waited for");
        let mut command = Command::new(std::env::current_exe().expect("the test executable"));
        command
            .args(["--exact", HELD, "--nocapture", "--test-threads", "1"])
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let start = Start::named(&mut command, HELD_AT, "held");
        let marker = start.place().join("started");
        let fifo = start.place().join("fifo");
        let script = format!("exec 3< {}", super::super::shell_word(&fifo));
        let needle = [script.as_bytes(), b"\0"].concat();
        let mut caller = command.spawn().expect("the test executable starts");
        let begun = Instant::now();
        while !marker.exists() {
            let ended = caller.try_wait().expect("the caller is waited for");
            assert_eq!(ended, None, "the caller ended ahead of its writer's start");
            if begun.elapsed() > RESTART {
                let ended = (caller.kill(), caller.wait());
                panic!("the caller started no writer within {RESTART:?}: {ended:?}");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let stood = runs(&needle);
        let group = -libc::pid_t::try_from(caller.id()).expect("a process id fits");
        // SAFETY: A negated leader PID directs `kill` to the process group. The group's leader
        // remains unreaped, since this thread is its one waiter and has reaped no child, so the
        // group is the caller's.
        let killed = unsafe { libc::kill(group, libc::SIGKILL) };
        let reaped = caller.wait().expect("the caller is reaped");
        assert!(
            stood,
            "the writer runs before the kill of its caller's group"
        );
        assert_eq!((killed, reaped.signal()), (0, Some(libc::SIGKILL)));
        let begun = Instant::now();
        while runs(&needle) {
            let waited = begun.elapsed();
            assert!(waited < Duration::from_secs(30), "the writer still runs");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
